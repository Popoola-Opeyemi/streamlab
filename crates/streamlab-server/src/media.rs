use std::{
    ffi::OsStr,
    io,
    path::{Component, Path, PathBuf},
    process::Output,
    time::Duration,
};

use axum::{
    extract::{multipart::MultipartRejection, Multipart, State},
    http::StatusCode,
    Json,
};
use cap_std::{ambient_authority, fs::Dir};
use serde::{Deserialize, Serialize};
use streamlab_core::{Video, VideoMetadata};
use tempfile::TempPath;
use tokio::{fs::File, io::AsyncWriteExt, process::Command};

use crate::{
    db::Record,
    errors::{ApiError, ApiResult, ErrorDetail},
    App,
};

const FORMATS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpegts,mpeg,flv,ogg";

#[derive(Default, Serialize)]
pub(crate) struct UploadResult {
    videos: Vec<Video>,
    errors: Vec<UploadError>,
}

#[derive(Serialize)]
struct UploadError {
    filename: String,
    #[serde(flatten)]
    detail: ErrorDetail,
}

impl UploadResult {
    async fn add(
        &mut self,
        state: &App,
        filename: String,
        staged: ApiResult<TempPath>,
        host: std::net::IpAddr,
    ) {
        let result = match staged {
            Ok(staged) => ingest(state, &filename, staged).await,
            Err(error) => Err(error),
        };
        match result {
            Ok(record) => match state.video(&record, host).await {
                Ok(video) => self.videos.push(video),
                Err(error) => self.errors.push(UploadError {
                    filename,
                    detail: error.1,
                }),
            },
            Err(error) => self.errors.push(UploadError {
                filename,
                detail: error.1,
            }),
        }
    }
}

pub(crate) async fn upload(
    State(state): State<App>,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult<(StatusCode, Json<UploadResult>)> {
    let mut multipart = multipart
        .map_err(|error| ApiError::new(error.status(), "invalid_multipart", error.body_text()))?;
    // Parse the entire request before publishing any records. A malformed or oversized
    // request drops all temporary files, even if some complete fields preceded the error.
    let mut batch = Vec::new();
    while let Some(mut field) = multipart.next_field().await? {
        if field.name() != Some("files") || field.file_name().is_none() {
            return Err(ApiError::bad_request(
                "invalid_multipart",
                "Send file parts named files",
            ));
        }
        let filename = field.file_name().unwrap_or_default().to_owned();
        let mut staged = valid_source(&filename).and_then(|()| create_stage(&state.video_dir()));
        while let Some(chunk) = field.chunk().await? {
            if let Ok((file, _)) = &mut staged {
                if let Err(error) = file.write_all(&chunk).await {
                    staged = Err(ApiError::internal(error));
                }
            }
        }
        let staged = match staged {
            Ok((mut file, path)) => file
                .flush()
                .await
                .map(|()| path)
                .map_err(ApiError::internal),
            Err(error) => Err(error),
        };
        batch.push((filename, staged));
    }
    if batch.is_empty() {
        return Err(ApiError::bad_request(
            "invalid_multipart",
            "Send at least one file part named files",
        ));
    }
    let host = state.advertised_host().await?;
    let mut result = UploadResult::default();
    for (filename, staged) in batch {
        result.add(&state, filename, staged, host).await;
    }
    Ok((StatusCode::CREATED, Json(result)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportRequest {
    #[serde(default, deserialize_with = "crate::api::present")]
    filenames: Option<Vec<String>>,
}

pub(crate) async fn import(
    State(state): State<App>,
    body: Result<Json<ImportRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<(StatusCode, Json<UploadResult>)> {
    let Json(request) = body?;
    let import_dir = state.config.import_dir.clone();
    let (dir, filenames) = tokio::task::spawn_blocking(move || -> ApiResult<_> {
        let dir =
            Dir::open_ambient_dir(import_dir, ambient_authority()).map_err(ApiError::internal)?;
        let filenames = match request.filenames {
            Some(names) => names,
            None => {
                let mut names = Vec::new();
                for entry in dir.entries().map_err(ApiError::internal)? {
                    let entry = entry.map_err(ApiError::internal)?;
                    if entry.file_type().map_err(ApiError::internal)?.is_file() {
                        if let Ok(name) = entry.file_name().into_string() {
                            if supported_extension(&name) {
                                names.push(name);
                            }
                        }
                    }
                }
                names.sort_unstable();
                names
            }
        };
        Ok((dir, filenames))
    })
    .await
    .map_err(ApiError::internal)??;
    let dir = std::sync::Arc::new(dir);
    let host = state.advertised_host().await?;
    let mut result = UploadResult::default();
    for relative in filenames {
        let staged = stage_import(&state, dir.clone(), &relative).await;
        let filename = Path::new(&relative)
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or(&relative)
            .to_owned();
        let error_name = staged.is_err().then_some(relative);
        result
            .add(&state, error_name.unwrap_or(filename), staged, host)
            .await;
    }
    Ok((StatusCode::CREATED, Json(result)))
}

async fn stage_import(
    state: &App,
    dir: std::sync::Arc<Dir>,
    relative: &str,
) -> ApiResult<TempPath> {
    let invalid_path = || {
        ApiError::bad_request(
            "invalid_import_path",
            "Use a relative path to a regular file in the import directory",
        )
    };
    let path = PathBuf::from(relative);
    if relative.contains('\\')
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(invalid_path());
    }
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(invalid_path)?;
    valid_source(name)?;
    let source = tokio::task::spawn_blocking(move || -> ApiResult<_> {
        let open_error = |error: io::Error| {
            let code = if error.kind() == io::ErrorKind::NotFound {
                "import_not_found"
            } else {
                "invalid_import_path"
            };
            ApiError::bad_request(
                code,
                "The import file is unavailable inside the import directory",
            )
        };
        if !dir.symlink_metadata(&path).map_err(open_error)?.is_file() {
            return Err(invalid_path());
        }
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = dir.open_with(path, &options).map_err(open_error)?;
        if !file.metadata().map_err(open_error)?.is_file() {
            return Err(invalid_path());
        }
        Ok(file.into_std())
    })
    .await
    .map_err(ApiError::internal)??;
    let (mut file, staged) = create_stage(&state.video_dir())?;
    tokio::io::copy(&mut File::from_std(source), &mut file)
        .await
        .map_err(ApiError::internal)?;
    file.flush().await.map_err(ApiError::internal)?;
    Ok(staged)
}

fn create_stage(dir: &Path) -> ApiResult<(File, TempPath)> {
    let (file, path) = tempfile::Builder::new()
        .prefix("media-")
        .rand_bytes(24)
        .tempfile_in(dir)
        .map_err(ApiError::internal)?
        .into_parts();
    Ok((File::from_std(file), path))
}

async fn ingest(state: &App, filename: &str, path: TempPath) -> ApiResult<Record> {
    let media_key = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| ApiError::internal("invalid generated media key"))?
        .to_owned();
    let _permit = state
        .media_jobs
        .acquire()
        .await
        .map_err(ApiError::internal)?;
    let metadata = probe(&state.config.ffprobe, &path).await?;
    let thumbnail = thumbnail(state, &path, &media_key).await.map_err(|error| {
        tracing::warn!(%error, %filename, "thumbnail generation failed");
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "thumbnail_failed",
            "Could not decode a video frame. Check the file and FFmpeg installation.",
        )
    })?;
    let store = state.store.clone();
    let filename = filename.to_owned();
    state
        .tasks
        .spawn(async move {
            let record = store.insert(media_key, filename, metadata).await?;
            path.keep().map_err(ApiError::internal)?;
            thumbnail.keep().map_err(ApiError::internal)?;
            Ok(record)
        })
        .await
        .map_err(ApiError::internal)?
}

async fn thumbnail(state: &App, input: &Path, key: &str) -> anyhow::Result<TempPath> {
    let temp = tempfile::Builder::new()
        .suffix(".jpg")
        .tempfile_in(state.thumbnail_dir())?
        .into_temp_path();
    let mut command = Command::new(&state.config.engine.ffmpeg);
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            FORMATS,
            "-threads",
            "1",
            "-i",
        ])
        .arg(input)
        .args([
            "-map",
            "0:V:0",
            "-frames:v",
            "1",
            "-filter_threads",
            "1",
            "-vf",
            "scale='min(480,iw)':-2",
            "-threads",
            "1",
            "-f",
            "image2",
            "-update",
            "1",
        ])
        .arg(&*temp);
    let output = run(&mut command).await?;
    anyhow::ensure!(
        output.status.success(),
        "FFmpeg could not create a thumbnail: {}",
        diagnostic(&output)
    );
    anyhow::ensure!(
        tokio::fs::metadata(&temp).await?.len() > 0,
        "FFmpeg did not produce a thumbnail"
    );
    let target = state.thumbnail_dir().join(format!("{key}.jpg"));
    temp.persist_noclobber(&target)?;
    Ok(TempPath::try_from_path(target)?)
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<ProbeStream>,
    format: ProbeFormat,
}

#[derive(Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    disposition: Option<Disposition>,
}

#[derive(Deserialize)]
struct Disposition {
    attached_pic: u8,
}

async fn probe(executable: &Path, input: &Path) -> ApiResult<VideoMetadata> {
    let mut command = Command::new(executable);
    command.args(["-v", "error", "-protocol_whitelist", "file", "-format_whitelist", FORMATS, "-max_streams", "64",
        "-show_entries", "stream=codec_type,codec_name,width,height,duration,avg_frame_rate,r_frame_rate:stream_disposition=attached_pic:format=duration",
        "-of", "json", "-i"]).arg(input);
    let output = run(&mut command).await.map_err(|error| {
        tracing::warn!(%error, "FFprobe failed");
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "probe_failed", "FFprobe could not inspect this file. Check that FFprobe is installed and that the file can be read.")
    })?;
    let invalid_media =
        |message| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_video", message);
    if !output.status.success() {
        tracing::debug!(diagnostic = %diagnostic(&output), "FFprobe rejected source");
        return Err(invalid_media(
            "FFprobe did not recognize a supported video container",
        ));
    }
    let probe: Probe = serde_json::from_slice(&output.stdout).map_err(ApiError::internal)?;
    let video = probe
        .streams
        .iter()
        .find(|stream| {
            stream.codec_type.as_deref() == Some("video")
                && !stream
                    .disposition
                    .as_ref()
                    .is_some_and(|disposition| disposition.attached_pic != 0)
        })
        .ok_or_else(|| invalid_media("The file does not contain a video stream"))?;
    let audio_codec = probe
        .streams
        .iter()
        .find(|stream| stream.codec_type.as_deref() == Some("audio"))
        .and_then(|stream| stream.codec_name.clone());
    let (Some(width @ 1..), Some(height @ 1..), Some(video_codec)) =
        (video.width, video.height, video.codec_name.clone())
    else {
        return Err(invalid_media(
            "Video dimensions or codec could not be determined",
        ));
    };
    let duration_seconds = nonnegative(probe.format.duration.as_deref())
        .or_else(|| nonnegative(video.duration.as_deref()))
        .unwrap_or_default();
    let fps = frame_rate(video.avg_frame_rate.as_deref())
        .or_else(|| frame_rate(video.r_frame_rate.as_deref()))
        .unwrap_or_default();
    let size_bytes = tokio::fs::metadata(input)
        .await
        .map_err(ApiError::internal)?
        .len();
    Ok(VideoMetadata {
        duration_seconds,
        width,
        height,
        fps,
        video_codec,
        audio_codec,
        size_bytes,
    })
}

async fn run(command: &mut Command) -> anyhow::Result<Output> {
    command
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    Ok(tokio::time::timeout(Duration::from_secs(30), command.output()).await??)
}

fn diagnostic(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr[..output.stderr.len().min(2048)]).into_owned()
}

fn nonnegative(raw: Option<&str>) -> Option<f64> {
    raw?.parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && *number >= 0.0)
}

fn frame_rate(raw: Option<&str>) -> Option<f64> {
    let (numerator, denominator) = raw?.split_once('/')?;
    let rate = nonnegative(Some(numerator))? / nonnegative(Some(denominator))?;
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

pub(crate) fn valid_filename(name: &str) -> ApiResult<()> {
    if name.trim().is_empty()
        || matches!(name, "." | "..")
        || name.len() > 255
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(ApiError::bad_request(
            "invalid_filename",
            "Provide a filename of up to 255 bytes without path separators or control characters",
        ));
    }
    Ok(())
}

fn supported_extension(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi")
}

fn valid_source(name: &str) -> ApiResult<()> {
    valid_filename(name)?;
    if !supported_extension(name) {
        return Err(ApiError::bad_request(
            "unsupported_extension",
            "Use MP4, MOV, MKV, WebM or AVI",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_rates_are_finite_and_positive() {
        assert!((frame_rate(Some("30000/1001")).unwrap() - 29.97003).abs() < 0.00001);
        for rate in ["0/0", "1/0", "-1/1", "NaN/1", "1", "0/1"] {
            assert_eq!(frame_rate(Some(rate)), None);
        }
    }

    #[test]
    fn source_extensions_and_display_names_have_different_rules() {
        for name in ["x.mp4", "x.MOV", "x.mkv", "x.avi", "x.webm"] {
            assert!(valid_source(name).is_ok());
        }
        for name in ["a.mov.exe", "../a.mp4", "a\n.mp4", "display"] {
            assert!(valid_source(name).is_err());
        }
        assert!(valid_filename("display").is_ok());
    }
}
