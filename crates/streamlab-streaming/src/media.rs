use std::{
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use streamlab_core::StreamSpec;
use tokio::{fs, process::Command, sync::watch, time};

use crate::{
    process::{Process, ReapError},
    Settings,
};

pub(crate) struct Media {
    pub input: PathBuf,
    pub audio: Option<&'static str>,
    pub video_copy: bool,
}

impl Media {
    pub(crate) async fn prepare(
        settings: &Settings,
        spec: &StreamSpec,
        cancelled: &mut watch::Receiver<()>,
    ) -> Result<Option<Self>> {
        let input = fs::canonicalize(&spec.input)
            .await
            .with_context(|| format!("source file is unavailable: {}", spec.input.display()))?;
        let audio = audio_encoder(spec.metadata.audio_codec.as_deref(), spec.convert_audio);
        let video_copy = compatible_video(&spec.metadata.video_codec);
        if video_copy {
            return Ok(Some(Self {
                input,
                audio,
                video_copy,
            }));
        }
        if !spec.compatibility_conversion {
            bail!(
                "video codec {} requires enabling compatibility conversion to H.264",
                spec.metadata.video_codec
            );
        }

        let metadata = fs::metadata(&input).await?;
        let modified = metadata.modified()?.duration_since(UNIX_EPOCH)?.as_nanos();
        let output = settings.cache.join(crate::cache::filename(
            &input,
            metadata.len(),
            modified,
            spec.convert_audio,
        ));
        if !cached(&output).await? {
            let permit = tokio::select! {
                biased;
                _ = cancelled.changed() => return Ok(None),
                permit = settings.conversions.acquire() => permit?,
            };
            if !cached(&output).await? {
                let temporary = tempfile::Builder::new()
                    .prefix(".conversion-")
                    .suffix(".mp4")
                    .tempfile_in(&settings.cache)?
                    .into_temp_path();
                let temporary_file: &Path = temporary.as_ref();
                #[cfg(target_os = "macos")]
                let hardware_error = match convert(
                    settings,
                    &input,
                    temporary_file,
                    audio,
                    "h264_videotoolbox",
                    cancelled,
                )
                .await
                {
                    Ok(true) => {
                        fs::rename(temporary_file, &output).await?;
                        return Ok(Some(Self {
                            input: output,
                            audio: audio.map(|_| "copy"),
                            video_copy,
                        }));
                    }
                    Ok(false) => return Ok(None),
                    Err(error) if error.is::<ReapError>() => return Err(error),
                    Err(error) => {
                        tracing::warn!(path = %spec.path, %error, "VideoToolbox failed, falling back to libx264");
                        Some(error)
                    }
                };
                #[cfg(not(target_os = "macos"))]
                let hardware_error: Option<anyhow::Error> = None;

                let converted = convert(
                    settings,
                    &input,
                    temporary_file,
                    audio,
                    "libx264",
                    cancelled,
                )
                .await
                .with_context(|| match hardware_error {
                    Some(error) => format!("VideoToolbox also failed: {error:#}"),
                    None => "H.264 compatibility conversion failed".to_owned(),
                })?;
                if !converted {
                    return Ok(None);
                }
                fs::rename(temporary_file, &output).await?;
            }
            drop(permit);
        }
        Ok(Some(Self {
            input: output,
            audio: audio.map(|_| "copy"),
            video_copy,
        }))
    }
}

fn compatible_video(codec: &str) -> bool {
    matches!(codec, "h264" | "hevc" | "h265")
}

fn audio_encoder(codec: Option<&str>, convert_audio: bool) -> Option<&'static str> {
    let codec = codec?;
    if convert_audio {
        Some("aac")
    } else if matches!(codec, "aac" | "mp3" | "opus") {
        Some("copy")
    } else {
        None
    }
}

async fn cached(path: &Path) -> Result<bool> {
    match fs::metadata(path).await {
        Ok(metadata) => Ok(metadata.is_file() && metadata.len() != 0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("could not check the compatibility cache"),
    }
}

async fn convert(
    settings: &Settings,
    input: &Path,
    output: &Path,
    audio: Option<&str>,
    encoder: &str,
    cancelled: &mut watch::Receiver<()>,
) -> Result<bool> {
    let mut command = Command::new(&settings.ffmpeg);
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "warning",
            "-y",
            "-i",
        ])
        .arg(input)
        .args([
            "-map",
            "0:V:0",
            "-c:v",
            encoder,
            "-pix_fmt",
            "yuv420p",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
        ]);
    if encoder == "libx264" {
        command.args(["-preset", "veryfast", "-crf", "21"]);
    } else {
        command.args(["-allow_sw", "0", "-b:v", "5M"]);
    }
    if let Some(audio) = audio {
        command.args(["-map", "0:a:0", "-c:a", audio]);
    }
    command.args(["-f", "mp4"]).arg(output);
    let mut child =
        Process::spawn(&mut command).context("could not start compatibility conversion")?;
    let exit = tokio::select! {
        biased;
        _ = cancelled.changed() => {
            child.stop().await.map_err(|error| ReapError::new("cancelled conversion", error))?;
            return Ok(false);
        }
        exit = time::timeout(Duration::from_secs(3600), child.wait()) => exit,
    };
    child
        .stop()
        .await
        .map_err(|error| ReapError::new("compatibility conversion", error))?;
    child.collect_logs().await;
    let exit = exit.context("compatibility conversion timed out")??;
    if !exit.success() {
        bail!(
            "{encoder} conversion exited ({exit}): {}",
            child.diagnostic()
        );
    }
    if !cached(output).await? {
        bail!("{encoder} produced an empty compatibility cache file");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{audio_encoder, compatible_video};

    #[test]
    fn video_copy_compatibility() {
        for codec in ["h264", "hevc", "h265"] {
            assert!(compatible_video(codec));
        }
        for codec in ["vp8", "vp9", "av1", "mpeg4"] {
            assert!(!compatible_video(codec));
        }
    }

    #[test]
    fn selects_optional_audio_mapping() {
        assert_eq!(audio_encoder(None, true), None);
        assert_eq!(audio_encoder(Some("aac"), true), Some("aac"));
        assert_eq!(audio_encoder(Some("opus"), false), Some("copy"));
        assert_eq!(audio_encoder(Some("opus"), true), Some("aac"));
        assert_eq!(audio_encoder(Some("pcm_s16le"), false), None);
        assert_eq!(audio_encoder(Some("pcm_s16le"), true), Some("aac"));
    }
}
