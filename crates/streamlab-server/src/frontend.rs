use axum::{
    http::{header, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};

include!(concat!(env!("OUT_DIR"), "/frontend_assets.rs"));

pub(crate) async fn serve(method: Method, uri: Uri) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    let asset = ASSETS.iter().find(|(name, _)| *name == path);
    let asset = match asset {
        Some(asset) => asset,
        None if !path.rsplit('/').next().unwrap_or_default().contains('.')
            && !path.starts_with("assets/") =>
        {
            match ASSETS.iter().find(|(name, _)| *name == "index.html") {
                Some(index) => index,
                None => return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(header::CACHE_CONTROL, "no-store")],
                    "The frontend build is unavailable. Open the Vite development server, or build frontend/dist and rebuild StreamLab.",
                ).into_response(),
            }
        }
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    let (name, bytes) = *asset;
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let cache = if name == "index.html" {
        "no-cache"
    } else {
        "public, max-age=3600"
    };
    (
        [
            (header::CONTENT_TYPE, mime.as_ref()),
            (header::CACHE_CONTROL, cache),
        ],
        if method == Method::HEAD { &[] } else { bytes },
    )
        .into_response()
}
