use std::{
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

use crate::{
    demand::Demand,
    media::Media,
    process::{Process, ReapError},
    Settings,
};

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
        if let Err(error) = settings.control.delete(&spec.path).await {
            tracing::warn!(path = %spec.path, %error, "could not disarm the failed publisher");
        }
        if error.is::<ReapError>() {
            return Err(error);
        }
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
    let Some(media) = Media::prepare(settings, spec, cancelled).await? else {
        return Ok(());
    };
    if cancelled.has_changed().unwrap_or(true) {
        return Ok(());
    }
    let mut demand = if spec.mode == PublishMode::OnDemand {
        Some(Demand::open(&settings.runtime, generation)?)
    } else {
        None
    };
    settings
        .control
        .add(&spec.path, demand.as_ref().map(Demand::hook))
        .await?;
    update(status, |status| status.video_copy = Some(media.video_copy));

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
            Err(error) if error.is::<ReapError>() => return Err(error),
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
    let mut command = Command::new(&settings.ffmpeg);
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "warning",
            "-re",
            "-stream_loop",
            "-1",
            "-i",
        ])
        .arg(&media.input)
        .args(["-map", "0:V:0", "-c:v", "copy"]);
    if let Some(audio) = media.audio {
        command.args(["-map", "0:a:0", "-c:a", audio]);
    }
    command
        .args(["-f", "rtsp", "-rtsp_transport", "tcp"])
        .arg(format!("rtsp://{}/{}", settings.publish, spec.path));
    let mut child = Process::spawn(&mut command).context("could not start FFmpeg publisher")?;

    let mut last_online = Instant::now();
    let mut online_since = None;
    let mut last_packet = Instant::now();
    let mut bytes = 0;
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
                Ok(Some(observed)) if observed.online && observed.available => {
                    last_online = Instant::now();
                    let since = online_since.get_or_insert(last_online);
                    *stable |= since.elapsed() >= STABLE_TIME;
                    if observed.inbound_bytes != bytes {
                        bytes = observed.inbound_bytes;
                        last_packet = Instant::now();
                    }
                    update(status, |status| {
                        status.state = StreamState::Streaming;
                        status.readers = observed.reader_count;
                        status.error = None;
                    });
                    if last_packet.elapsed() >= STALL_TIMEOUT {
                        bail!("MediaMTX stopped receiving packets from FFmpeg");
                    }
                }
                unknown => {
                    online_since = None;
                    update(status, |status| {
                        status.state = StreamState::Starting;
                        status.readers = 0;
                    });
                    if last_online.elapsed() >= READY_TIMEOUT {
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
        .map_err(|error| ReapError::new("FFmpeg publisher", error))?;
    child.collect_logs().await;
    completed.map_err(|error| with_log(error, &child))
}

fn with_log(error: anyhow::Error, child: &Process) -> anyhow::Error {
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
