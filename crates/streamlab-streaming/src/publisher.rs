use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{bail, Context, Result};
use streamlab_core::{PublishMode, RuntimeStatus, StreamSpec, StreamState};
use tokio::{
    process::Command,
    sync::watch,
    time::{self, Instant},
};

use crate::{demand::Demand, process::Process, Settings};

const POLL: Duration = Duration::from_millis(350);
const READY_TIMEOUT: Duration = Duration::from_secs(12);
const STALL_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESTARTS: u32 = 3;
const STABLE_TIME: Duration = Duration::from_secs(30);

type Status = Mutex<RuntimeStatus>;

pub(crate) async fn run(
    settings: Arc<Settings>,
    spec: StreamSpec,
    generation: u64,
    mut cancelled: watch::Receiver<()>,
    status: Arc<Status>,
) -> Result<()> {
    let result = manage(&settings, &spec, generation, &mut cancelled, &status).await;
    if let Err(error) = result {
        tracing::warn!(path = %spec.path, %error, "publisher stopped");
        update(&status, |status| {
            status.state = StreamState::Error;
            status.error = Some(format!("{error:#}"));
            status.readers = 0;
        });
    }
    Ok(())
}

async fn manage(
    settings: &Settings,
    spec: &StreamSpec,
    generation: u64,
    cancelled: &mut watch::Receiver<()>,
    status: &Status,
) -> Result<()> {
    let media = Media::from_spec(spec)?;
    let mut demand = if spec.mode == PublishMode::OnDemand {
        Some(Demand::open(&settings.runtime, generation)?)
    } else {
        None
    };
    settings
        .control
        .add(&spec.path, demand.as_ref().map(Demand::hook))
        .await?;
    update(status, |status| status.video_copy = Some(true));

    let mut failures = 0;
    loop {
        if cancelled.has_changed().unwrap_or(true) {
            return Ok(());
        }
        if let Some(demand) = demand.as_mut() {
            if !demand.requested()? {
                if !settings.control.healthy().await {
                    bail!("MediaMTX Control API is unavailable");
                }
                failures = 0;
                update(status, |status| {
                    status.state = StreamState::WaitingForClients;
                    status.readers = 0;
                });
                tokio::select! {
                    _ = cancelled.changed() => return Ok(()),
                    _ = time::sleep(POLL) => continue,
                }
            }
        }

        update(status, |status| status.state = StreamState::Starting);
        let mut stable = false;
        let publication = publish(
            settings,
            spec,
            &media,
            demand.as_mut(),
            cancelled,
            status,
            &mut stable,
        )
        .await;
        match publication {
            Ok(End::Cancelled) => return Ok(()),
            Ok(End::Idle) => continue,
            Err(error) => {
                if stable {
                    failures = 0;
                }
                update(status, |status| {
                    status.state = StreamState::Error;
                    status.readers = 0;
                    status.error = Some(format!("{error:#}"));
                });
                if failures == MAX_RESTARTS {
                    return Err(error);
                }
                let delay = Duration::from_millis(500 * (1 << failures));
                tokio::select! {
                    _ = cancelled.changed() => return Ok(()),
                    _ = time::sleep(delay) => {}
                }
                if let Some(demand) = demand.as_mut() {
                    if !demand.requested()? {
                        continue;
                    }
                }
                failures += 1;
                update(status, |status| {
                    status.restarts = status.restarts.saturating_add(1)
                });
            }
        }
    }
}

enum End {
    Idle,
    Cancelled,
}

async fn publish(
    settings: &Settings,
    spec: &StreamSpec,
    media: &Media,
    mut demand: Option<&mut Demand>,
    cancelled: &mut watch::Receiver<()>,
    status: &Status,
    stable: &mut bool,
) -> Result<End> {
    let url = format!("rtsp://{}/{}", settings.publish, spec.path);
    let mut command = publisher_command(&settings.ffmpeg, media, &url);
    let mut child = Process::spawn(&mut command).context("could not start FFmpeg publisher")?;

    let started = Instant::now();
    let mut online_since = None;
    let mut last_packet = Instant::now();
    let mut bytes = None;
    let mut tick = time::interval(POLL);
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let completed = async {
        loop {
            tokio::select! {
                biased;
                _ = cancelled.changed() => return Ok(End::Cancelled),
                exit = child.wait() => bail!("FFmpeg publisher exited ({})", exit?),
                _ = tick.tick() => {}
            }
            if let Some(demand) = demand.as_mut() {
                if !demand.requested()? {
                    return Ok(End::Idle);
                }
            }

            let path = settings.control.path(&spec.path).await;
            match path {
                Ok(Some(observed)) if observed.streaming() => {
                    let since = online_since.get_or_insert_with(Instant::now);
                    *stable = since.elapsed() >= STABLE_TIME;
                    if observed.bytes().is_none() || observed.bytes() != bytes {
                        bytes = observed.bytes();
                        last_packet = Instant::now();
                    }
                    update(status, |status| {
                        status.state = StreamState::Streaming;
                        status.readers = observed.readers();
                        status.error = None;
                    });
                    if last_packet.elapsed() >= STALL_TIMEOUT {
                        bail!("MediaMTX stopped receiving packets from FFmpeg");
                    }
                }
                unknown => {
                    update(status, |status| {
                        status.state = StreamState::Starting;
                        status.readers = 0;
                    });
                    if started.elapsed() >= READY_TIMEOUT {
                        unknown?;
                        bail!("MediaMTX did not report the FFmpeg publisher online");
                    }
                }
            }
        }
    }
    .await;

    child
        .stop()
        .await
        .context("could not reap FFmpeg publisher")?;
    child.collect_logs().await;
    completed.map_err(|error| with_log(error, &child))
}

pub(crate) fn with_log(error: anyhow::Error, child: &Process) -> anyhow::Error {
    let output = child.diagnostic();
    if output.is_empty() {
        error
    } else {
        anyhow::anyhow!("{error:#}: {output}")
    }
}

fn update(status: &Status, change: impl FnOnce(&mut RuntimeStatus)) {
    let mut status = status.lock().unwrap();
    if status.state != StreamState::Stopping {
        change(&mut status);
    }
}

struct Media {
    input: std::path::PathBuf,
    audio: Option<&'static str>,
}

impl Media {
    fn from_spec(spec: &StreamSpec) -> Result<Self> {
        if !matches!(spec.metadata.video_codec.as_str(), "h264" | "hevc" | "h265") {
            bail!(
                "video codec {} requires compatibility conversion to H.264",
                spec.metadata.video_codec
            );
        }
        Ok(Self {
            input: spec.input.clone(),
            audio: audio_encoder(spec),
        })
    }
}

fn audio_encoder(spec: &StreamSpec) -> Option<&'static str> {
    let codec = spec.metadata.audio_codec.as_deref()?;
    if spec.convert_audio && codec != "aac" {
        Some("aac")
    } else if matches!(
        codec,
        "aac" | "mp3" | "mp2" | "opus" | "pcm_alaw" | "pcm_mulaw"
    ) {
        Some("copy")
    } else {
        None
    }
}

fn publisher_command(ffmpeg: &std::path::Path, media: &Media, url: &str) -> Command {
    let mut command = Command::new(ffmpeg);
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "warning",
            "-re",
            "-stream_loop",
            "-1",
            "-fflags",
            "+genpts",
            "-i",
        ])
        .arg(&media.input)
        .args(["-map", "0:V:0", "-c:v", "copy"]);
    if let Some(audio) = media.audio {
        command.args(["-map", "0:a:0", "-c:a", audio]);
    } else {
        command.arg("-an");
    }
    command
        .args(["-f", "rtsp", "-rtsp_transport", "tcp"])
        .arg(url);
    command
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn loops_at_input_rate_and_maps_only_selected_streams() {
        for audio in [None, Some("copy"), Some("aac")] {
            let media = Media { input: "path with spaces.mp4".into(), audio, video_copy: true };
            let url = "rtsp://127.0.0.1:8554/camera-01";
            let cmd = publisher_command("ffmpeg".as_ref(), &media, url);
            let args: Vec<_> = cmd.as_std().get_args().map(|arg| arg.to_str().unwrap()).collect();
            assert!(args.windows(3).any(|a| a == ["-re", "-stream_loop", "-1"]));
            for pair in [["-fflags", "+genpts"], ["-i", "path with spaces.mp4"], ["-c:v", "copy"], ["-rtsp_transport", "tcp"]] {
                assert!(args.windows(2).any(|a| a == pair));
            }
            assert_eq!(args.last(), Some(&url));
            assert_eq!(args.contains(&"-an"), audio.is_none());
            if let Some(codec) = audio {
                assert!(args.windows(2).any(|a| a == ["-c:a", codec]));
            }
        }
    }
}
