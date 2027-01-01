use std::{convert::Infallible, net::IpAddr, time::Duration};

use axum::{
    extract::{rejection::JsonRejection, FromRequestParts, Path, State},
    http::{header, request::Parts, StatusCode},
    response::{
        sse::{Event, KeepAlive},
        Sse,
    },
    Json,
};
use futures_util::{stream as futures_stream, StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};
use streamlab_core::{PublishMode, Stream, StreamSpec, Video};

use crate::{
    db::Record,
    errors::{ApiError, ApiResult, ErrorDetail},
    media::valid_filename,
    App, AppState,
};

pub(crate) struct CameraId(i64);

impl<S: Send + Sync> FromRequestParts<S> for CameraId {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(id) = Path::<i64>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::bad_request("invalid_id", "The camera ID must be an integer"))?;
        Ok(Self(id))
    }
}

#[derive(Serialize)]
pub(crate) struct Health {
    status: &'static str,
    rtsp_healthy: bool,
}

pub(crate) async fn health(State(state): State<App>) -> Json<Health> {
    let rtsp_healthy = state.engine.healthy().await;
    Json(Health {
        status: if rtsp_healthy { "ok" } else { "degraded" },
        rtsp_healthy,
    })
}

pub(crate) async fn videos(State(state): State<App>) -> ApiResult<Json<Vec<Video>>> {
    let records = state.store.list().await?;
    let host = state.advertised_host().await?;
    let state_ref = &state;
    let videos = futures_stream::iter(records)
        .map(|record| async move { state_ref.video(&record, host).await })
        .buffered(8)
        .try_collect()
        .await?;
    Ok(Json(videos))
}

pub(crate) async fn video(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<Json<Video>> {
    let record = state.store.get(id).await?;
    Ok(Json(
        state.video(&record, state.advertised_host().await?).await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VideoPatch {
    #[serde(default, deserialize_with = "present")]
    camera_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    filename: Option<String>,
    #[serde(default, deserialize_with = "present")]
    mode: Option<PublishMode>,
    #[serde(default, deserialize_with = "present")]
    compatibility_conversion: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    convert_audio: Option<bool>,
}

pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

pub(crate) async fn update_video(
    State(state): State<App>,
    CameraId(id): CameraId,
    body: Result<Json<VideoPatch>, JsonRejection>,
) -> ApiResult<Json<Video>> {
    let Json(patch) = body?;
    let _guard = state.camera_lock(id).await;
    let mut record = state.store.get(id).await?;
    if let Some(name) = patch.camera_name {
        let name = name.trim();
        if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
            return Err(ApiError::bad_request(
                "invalid_camera_name",
                "Provide a camera name of up to 255 bytes without control characters",
            ));
        }
        record.camera_name = name.to_owned();
    }
    if let Some(filename) = patch.filename {
        valid_filename(&filename)?;
        record.filename = filename;
    }
    record.compatibility_conversion = patch
        .compatibility_conversion
        .unwrap_or(record.compatibility_conversion);
    record.convert_audio = patch.convert_audio.unwrap_or(record.convert_audio);
    let mode = patch.mode.unwrap_or(record.mode);
    let record = state.store.update(record, mode).await?;
    Ok(Json(
        state.video(&record, state.advertised_host().await?).await?,
    ))
}

pub(crate) async fn delete_video(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<StatusCode> {
    state
        .tasks
        .clone()
        .spawn(async move {
            let _guard = state.camera_lock(id).await;
            let record = state.store.get(id).await?;
            state
                .engine
                .stop(&record.path)
                .await
                .map_err(engine_error)?;
            state.store.delete(&record).await?;
            state.cleanup_deleted_media(&record.media_key).await;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
        .map_err(ApiError::internal)?
}

pub(crate) async fn thumbnail(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<([(header::HeaderName, &'static str); 2], Vec<u8>)> {
    let record = state.store.get(id).await?;
    let bytes = tokio::fs::read(state.thumbnail_dir().join(record.thumbnail))
        .await
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ApiError::not_found()
            } else {
                ApiError::internal(error)
            }
        })?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        bytes,
    ))
}

async fn snapshot(state: &AppState) -> ApiResult<Vec<Stream>> {
    let records = state.store.list().await?;
    let host = state.advertised_host().await?;
    Ok(futures_stream::iter(records)
        .map(|record| async move { state.stream(&record, host).await })
        .buffered(8)
        .collect()
        .await)
}

pub(crate) async fn streams(State(state): State<App>) -> ApiResult<Json<Vec<Stream>>> {
    Ok(Json(snapshot(&state).await?))
}

pub(crate) async fn stream(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<Json<Stream>> {
    let record = state.store.get(id).await?;
    Ok(Json(
        state.stream(&record, state.advertised_host().await?).await,
    ))
}

#[derive(Clone, Copy)]
enum Action {
    Start,
    Stop,
    Restart,
}

async fn change(state: App, id: i64, action: Action) -> ApiResult<Stream> {
    state
        .tasks
        .clone()
        .spawn(async move {
            let _guard = state.camera_lock(id).await;
            let record = state.store.get(id).await?;
            let host = state.advertised_host().await?;
            match action {
                Action::Start => start_record(&state, &record).await?,
                Action::Stop => state
                    .engine
                    .stop(&record.path)
                    .await
                    .map_err(engine_error)?,
                Action::Restart => {
                    state
                        .engine
                        .stop(&record.path)
                        .await
                        .map_err(engine_error)?;
                    start_record(&state, &record).await?;
                }
            }
            Ok(state.stream(&record, host).await)
        })
        .await
        .map_err(ApiError::internal)?
}

async fn start_record(state: &AppState, record: &Record) -> ApiResult<()> {
    if state.shutdown.is_cancelled() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "shutting_down",
            "The server is shutting down",
        ));
    }
    let input = state.video_dir().join(&record.media_key);
    if !tokio::fs::try_exists(&input)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "source_missing",
            "The stored source video is missing",
        ));
    }
    state
        .engine
        .start(StreamSpec {
            path: record.path.clone(),
            input,
            metadata: record.metadata.clone(),
            mode: record.mode,
            compatibility_conversion: record.compatibility_conversion,
            convert_audio: record.convert_audio,
        })
        .await
        .map_err(engine_error)
}

fn engine_error(error: anyhow::Error) -> ApiError {
    tracing::warn!(%error, "streaming engine operation failed");
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "stream_operation_failed",
        error.to_string(),
    )
}

pub(crate) async fn start(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<Json<Stream>> {
    Ok(Json(change(state, id, Action::Start).await?))
}

pub(crate) async fn stop(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<Json<Stream>> {
    Ok(Json(change(state, id, Action::Stop).await?))
}

pub(crate) async fn restart(
    State(state): State<App>,
    CameraId(id): CameraId,
) -> ApiResult<Json<Stream>> {
    Ok(Json(change(state, id, Action::Restart).await?))
}

#[derive(Default, Serialize)]
pub(crate) struct BulkResult {
    streams: Vec<Stream>,
    errors: Vec<BulkError>,
}

#[derive(Serialize)]
struct BulkError {
    id: i64,
    #[serde(flatten)]
    detail: ErrorDetail,
}

async fn bulk(state: App, action: Action) -> ApiResult<Json<BulkResult>> {
    let records = state.store.list().await?;
    let results = futures_stream::iter(records.into_iter().map(|record| record.id))
        .map(|id| {
            let state = state.clone();
            async move { (id, change(state, id, action).await) }
        })
        .buffered(8);
    futures_util::pin_mut!(results);
    let mut batch = BulkResult::default();
    while let Some((id, result)) = results.next().await {
        match result {
            Ok(stream) => batch.streams.push(stream),
            Err(error) => batch.errors.push(BulkError {
                id,
                detail: error.1,
            }),
        }
    }
    Ok(Json(batch))
}

pub(crate) async fn start_all(State(state): State<App>) -> ApiResult<Json<BulkResult>> {
    bulk(state, Action::Start).await
}

pub(crate) async fn stop_all(State(state): State<App>) -> ApiResult<Json<BulkResult>> {
    bulk(state, Action::Stop).await
}

#[derive(Serialize)]
pub(crate) struct Settings {
    advertised_host: IpAddr,
    rtsp_host: IpAddr,
    rtsp_port: u16,
    interfaces: Vec<NetworkInterface>,
}

#[derive(Serialize, Eq, Ord, PartialEq, PartialOrd)]
struct NetworkInterface {
    name: String,
    address: IpAddr,
}

fn usable_ip(ip: IpAddr) -> bool {
    !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(ip) if ip.is_broadcast())
        && !matches!(ip, IpAddr::V6(ip) if (ip.segments()[0] & 0xffc0) == 0xfe80)
}

async fn read_settings(state: &AppState) -> ApiResult<Settings> {
    let mut interfaces = tokio::task::spawn_blocking(|| match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces
            .into_iter()
            .filter_map(|interface| {
                let address = interface.ip();
                (address.is_ipv4() && usable_ip(address)).then_some(NetworkInterface {
                    name: interface.name,
                    address,
                })
            })
            .collect::<Vec<_>>(),
        Err(error) => {
            tracing::warn!(%error, "could not enumerate network interfaces");
            Vec::new()
        }
    })
    .await
    .map_err(ApiError::internal)?;
    if !interfaces
        .iter()
        .any(|interface| interface.address == state.loopback())
    {
        interfaces.push(NetworkInterface {
            name: "loopback".into(),
            address: state.loopback(),
        });
    }
    interfaces.sort_unstable();
    interfaces.dedup();
    Ok(Settings {
        advertised_host: state.advertised_host().await?,
        rtsp_host: state.config.engine.rtsp_host,
        rtsp_port: state.config.engine.rtsp_port,
        interfaces,
    })
}

pub(crate) async fn settings(State(state): State<App>) -> ApiResult<Json<Settings>> {
    Ok(Json(read_settings(&state).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingsPatch {
    #[serde(default, deserialize_with = "present")]
    advertised_host: Option<String>,
}

pub(crate) async fn update_settings(
    State(state): State<App>,
    body: Result<Json<SettingsPatch>, JsonRejection>,
) -> ApiResult<Json<Settings>> {
    let Json(patch) = body?;
    if let Some(host) = patch.advertised_host {
        let host = host
            .trim()
            .parse::<IpAddr>()
            .ok()
            .filter(|ip| usable_ip(*ip))
            .ok_or_else(|| {
                ApiError::bad_request(
                    "invalid_advertised_host",
                    "Provide a usable IPv4 or IPv6 address",
                )
            })?;
        state.store.set_advertised_host(host).await?;
    }
    Ok(Json(read_settings(&state).await?))
}

pub(crate) async fn events(
    State(state): State<App>,
) -> ApiResult<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>> {
    let initial = serde_json::to_string(&snapshot(&state).await?).map_err(ApiError::internal)?;
    let events = async_stream::stream! {
        let mut previous = initial;
        yield Ok(Event::default().event("status").data(&previous));
        let period = Duration::from_secs(1);
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = state.shutdown.cancelled() => break,
                _ = interval.tick() => {}
            }
            let current = tokio::select! {
                biased;
                _ = state.shutdown.cancelled() => break,
                result = snapshot(&state) => result,
            };
            match current.and_then(|streams| serde_json::to_string(&streams).map_err(ApiError::internal)) {
                Ok(current) if current != previous => {
                    previous = current;
                    yield Ok(Event::default().event("status").data(&previous));
                }
                Err(error) => tracing::warn!(?error, "could not refresh SSE stream status"),
                _ => {}
            }
        }
    };
    Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}
