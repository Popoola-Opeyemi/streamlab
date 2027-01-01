use axum::{
    body::Body,
    extract::{rejection::PathRejection, OriginalUri, Path, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::Response,
};

use crate::{
    errors::{ApiError, ApiResult},
    App,
};

pub(crate) async fn get(
    State(state): State<App>,
    path: Result<Path<(String, String)>, PathRejection>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let port = state
        .config
        .engine
        .hls_port
        .ok_or_else(ApiError::not_found)?;
    let Path((camera, resource)) = path.map_err(|_| ApiError::not_found())?;
    let id: i64 = camera
        .strip_prefix("camera-")
        .and_then(|number| number.parse().ok())
        .filter(|id| *id > 0)
        .ok_or_else(ApiError::not_found)?;
    if camera != format!("camera-{id:02}") || !valid_resource(&resource) {
        return Err(ApiError::not_found());
    }
    state.store.get(id).await?;

    let mut upstream_url =
        reqwest::Url::parse(&format!("http://127.0.0.1:{port}/{camera}/{resource}"))
            .map_err(ApiError::internal)?;
    upstream_url.set_query(uri.query());
    let mut upstream =
        send_hls(&state.hls, method.clone(), upstream_url, &headers, &camera).await?;
    if upstream.status().is_redirection() {
        if let Some(location) = upstream
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
        {
            let prefix = format!("/{camera}/");
            if let Some(rest) = location.strip_prefix(&prefix) {
                let (next_resource, next_query) = rest
                    .split_once('?')
                    .map_or((rest, None), |(path, query)| (path, Some(query)));
                if valid_resource(next_resource) {
                    let mut next_url = reqwest::Url::parse(&format!(
                        "http://127.0.0.1:{port}/{camera}/{next_resource}"
                    ))
                    .map_err(ApiError::internal)?;
                    next_url.set_query(next_query);
                    upstream = send_hls(&state.hls, method, next_url, &headers, &camera).await?;
                }
            }
        }
    }
    let status = upstream.status();
    if status == StatusCode::NOT_FOUND {
        return Err(ApiError::new(
            status,
            "preview_not_ready",
            "The HLS preview is not ready",
        ));
    }
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        let mut response = ApiError::new(
            status,
            "invalid_preview_range",
            "The requested media range is unavailable",
        )
        .into_response();
        if let Some(value) = upstream.headers().get(header::CONTENT_RANGE) {
            response
                .headers_mut()
                .insert(header::CONTENT_RANGE, value.clone());
        }
        return Ok(response);
    }
    if !status.is_success() && status != StatusCode::NOT_MODIFIED {
        tracing::debug!(%status, %camera, %resource, "HLS upstream returned an error");
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "preview_unavailable",
            "The HLS preview could not be retrieved",
        ));
    }

    let mut response = Response::builder().status(status);
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::ETAG,
        header::LAST_MODIFIED,
        header::CACHE_CONTROL,
    ] {
        if let Some(value) = upstream.headers().get(&name) {
            response = response.header(name, value);
        }
    }
    response
        .body(Body::from_stream(upstream.bytes_stream()))
        .map_err(ApiError::internal)
}

use axum::response::IntoResponse;

async fn send_hls(
    client: &reqwest::Client,
    method: Method,
    url: reqwest::Url,
    headers: &HeaderMap,
    camera: &str,
) -> ApiResult<reqwest::Response> {
    let mut request = client.request(method, url);
    for name in [
        header::RANGE,
        header::IF_RANGE,
        header::IF_NONE_MATCH,
        header::IF_MODIFIED_SINCE,
    ] {
        if let Some(value) = headers.get(&name) {
            request = request.header(name, value.clone());
        }
    }
    request.send().await.map_err(|error| {
        tracing::debug!(%error, %camera, "HLS request failed");
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "preview_unavailable",
            "The HLS preview server is unavailable",
        )
    })
}

fn valid_resource(resource: &str) -> bool {
    resource.len() <= 255
        && resource.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        })
        && [".m3u8", ".mp4", ".m4s", ".ts"]
            .iter()
            .any(|extension| resource.ends_with(extension))
}
