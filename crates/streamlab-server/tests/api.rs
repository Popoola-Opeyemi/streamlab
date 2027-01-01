#![cfg(unix)]

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    time::Duration,
};
use streamlab_core::{EngineConfig, RuntimeStatus, StreamSpec, StreamState, StreamingEngine};
use streamlab_server::{router, AppState, ServerConfig};
use tempfile::TempDir;
use tower::ServiceExt;

#[derive(Default)]
struct Mock {
    active: Mutex<HashMap<String, StreamSpec>>,
    calls: Mutex<Vec<String>>,
}

#[async_trait]
impl StreamingEngine for Mock {
    async fn healthy(&self) -> bool {
        true
    }
    async fn start(&self, spec: StreamSpec) -> anyhow::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("start {}", spec.path));
        anyhow::ensure!(spec.path != "camera-02", "mock failure");
        self.active.lock().unwrap().insert(spec.path.clone(), spec);
        Ok(())
    }
    async fn stop(&self, path: &str) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push(format!("stop {path}"));
        tokio::task::yield_now().await;
        self.active.lock().unwrap().remove(path);
        Ok(())
    }
    async fn status(&self, path: &str) -> RuntimeStatus {
        let mut status = RuntimeStatus::default();
        if self.active.lock().unwrap().contains_key(path) {
            status.state = StreamState::Streaming;
        }
        status
    }
    async fn shutdown(&self) -> anyhow::Result<()> {
        self.active.lock().unwrap().clear();
        Ok(())
    }
}

struct Fixture {
    _root: TempDir,
    config: ServerConfig,
    engine: Arc<Mock>,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let data_dir = root.path().to_owned();
        let script = |name: &str, body: &str| {
            let path = data_dir.join(name);
            fs::write(
                &path,
                format!("#!/bin/sh\nset -eu\nfor last do :; done\n{body}\n"),
            )
            .unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            path
        };
        let ffprobe = script(
            "probe",
            r#"
[ "$(cat "$last")" = valid ] || exit 1
echo '{"streams":[{"codec_type":"video","codec_name":"h264","width":640,"height":360,"avg_frame_rate":"30000/1001"},{"codec_type":"audio","codec_name":"aac"}],"format":{"duration":"5.5"}}'
"#,
        );
        let ffmpeg = script("thumbnail", r#"printf jpeg > "$last""#);
        Self {
            config: ServerConfig {
                http_host: [127, 0, 0, 1].into(),
                http_port: 0,
                import_dir: data_dir.join("import"),
                frontend_dir: data_dir.join("ui"),
                ffprobe,
                max_upload_bytes: 4096,
                engine: EngineConfig {
                    data_dir,
                    ffmpeg,
                    mediamtx: "unused".into(),
                    rtsp_host: [0, 0, 0, 0].into(),
                    rtsp_port: 8554,
                    hls_port: None,
                    control_port: 9997,
                    conversion_jobs: 1,
                },
            },
            _root: root,
            engine: Arc::default(),
        }
    }
    async fn app(&self) -> Router {
        router(
            AppState::new(self.config.clone(), self.engine.clone())
                .await
                .unwrap(),
        )
    }
    async fn import(&self, app: &Router) -> Value {
        fs::write(self.config.import_dir.join("sample.MP4"), "valid").unwrap();
        fs::write(self.config.import_dir.join("ignore.txt"), "valid").unwrap();
        request(app, "POST", "/api/videos/import", json!({}), 201).await
    }
}

async fn request(app: &Router, method: &str, uri: &str, data: Value, status: u16) -> Value {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(data.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let actual = res.status();
    let bytes = to_bytes(res.into_body(), 65536).await.unwrap();
    assert_eq!(actual, status, "{uri} {bytes:?}");
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[tokio::test]
async fn import_rename_restart_delete_and_reopen() {
    let f = Fixture::new();
    let app = f.app().await;
    let result = f.import(&app).await;
    assert_eq!(result["errors"], json!([]));
    assert_eq!(result["videos"].as_array().unwrap().len(), 1);
    let v = &result["videos"][0];
    assert_eq!(v["metadata"]["audio_codec"], "aac");
    assert_eq!(v["metadata"]["size_bytes"], 5);
    assert_eq!(v["stream"]["rtsp_url"], "rtsp://127.0.0.1:8554/camera-01");
    assert!(v["stream"]["preview_url"].is_null());
    let thumbnail = app
        .clone()
        .oneshot(
            Request::get("/api/videos/1/thumbnail")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(thumbnail.headers()["content-type"], "image/jpeg");
    assert_eq!(
        &to_bytes(thumbnail.into_body(), 10).await.unwrap()[..],
        b"jpeg"
    );
    request(&app,"PATCH","/api/videos/1",json!({"filename":"new.mov","camera_name":"Front","mode":"on_demand","compatibility_conversion":true,"convert_audio":true}),200).await;
    request(
        &app,
        "PATCH",
        "/api/settings",
        json!({"advertised_host":"192.168.1.5"}),
        200,
    )
    .await;
    drop(app);
    let app = f.app().await;
    let v = request(&app, "GET", "/api/videos/1", Value::Null, 200).await;
    assert_eq!(v["camera_name"], "Front");
    assert_eq!(v["filename"], "new.mov");
    assert_eq!(v["stream"]["rtsp_url"], "rtsp://192.168.1.5:8554/camera-01");
    assert_eq!(
        v["stream"]["local_rtsp_url"],
        "rtsp://127.0.0.1:8554/camera-01"
    );
    let started = request(&app, "POST", "/api/streams/1/start", Value::Null, 200).await;
    assert_eq!(started["state"], "streaming");
    let spec = f.engine.active.lock().unwrap()["camera-01"].clone();
    assert!(spec.convert_audio && spec.compatibility_conversion);
    assert_eq!(spec.mode, streamlab_core::PublishMode::OnDemand);
    assert_eq!(fs::read_to_string(&spec.input).unwrap(), "valid");
    request(&app, "DELETE", "/api/videos/1", Value::Null, 204).await;
    assert!(f.engine.active.lock().unwrap().is_empty());
    assert!(!spec.input.exists());
    assert_eq!(
        fs::read_dir(f.config.engine.data_dir.join("thumbnails"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        f.import(&app).await["videos"][0]["stream"]["path"],
        "camera-02"
    );
}

#[tokio::test]
async fn concurrent_restarts_are_atomic_and_bulk_reports_failures() {
    let f = Fixture::new();
    let app = f.app().await;
    f.import(&app).await;
    f.import(&app).await;
    let restart = || request(&app, "POST", "/api/streams/1/restart", Value::Null, 200);
    tokio::join!(restart(), restart());
    assert_eq!(
        *f.engine.calls.lock().unwrap(),
        [
            "stop camera-01",
            "start camera-01",
            "stop camera-01",
            "start camera-01"
        ]
    );
    let bulk = request(&app, "POST", "/api/streams/start-all", Value::Null, 200).await;
    assert_eq!(bulk["errors"][0]["id"], 2);
    assert_eq!(bulk["streams"][0]["state"], "streaming");
    let stopped = request(&app, "POST", "/api/streams/stop-all", Value::Null, 200).await;
    assert_eq!(stopped["streams"].as_array().unwrap().len(), 2);
    assert_eq!(stopped["streams"][0]["state"], "stopped");
}

#[tokio::test]
async fn traversal_and_invalid_requests_are_structured_errors() {
    let f = Fixture::new();
    let app = f.app().await;
    std::os::unix::fs::symlink(&f.config.ffprobe, f.config.import_dir.join("link.mov")).unwrap();
    let batch = request(
        &app,
        "POST",
        "/api/videos/import",
        json!({"filenames":["../a.mov","/tmp/a.mov","link.mov","absent.avi","x.txt"]}),
        201,
    )
    .await;
    assert_eq!(batch["videos"], json!([]));
    assert_eq!(batch["errors"].as_array().unwrap().len(), 5);
    for (method, path, body, status) in [
        ("GET", "/api/videos/x", Value::Null, 400),
        ("GET", "/api/streams/1", Value::Null, 404),
        (
            "PATCH",
            "/api/settings",
            json!({"advertised_host":"0.0.0.0"}),
            400,
        ),
        ("PATCH", "/api/videos/1", json!({"path":"override"}), 422),
        ("GET", "/api/unknown", Value::Null, 404),
    ] {
        let res = request(&app, method, path, body, status).await;
        assert!(res["error"]["code"].is_string());
    }
}

async fn upload(app: &Router, files: &[(&str, &str)], expected: u16) -> Value {
    let mut body = String::new();
    for (name, data) in files {
        body.push_str(&format!("--boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\n\r\n{data}\r\n"));
    }
    body.push_str("--boundary--\r\n");
    let req = Request::post("/api/videos")
        .header("content-type", "multipart/form-data; boundary=boundary")
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), expected);
    serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap()
}

#[tokio::test]
async fn upload_partial_all_failed_and_request_limit_cleanup() {
    let f = Fixture::new();
    let app = f.app().await;
    let r = upload(
        &app,
        &[
            ("a.mp4", "valid"),
            ("bad.webm", "invalid"),
            ("bad.txt", "valid"),
        ],
        201,
    )
    .await;
    assert_eq!(r["videos"].as_array().unwrap().len(), 1);
    assert_eq!(r["errors"].as_array().unwrap().len(), 2);
    let failed = upload(&app, &[("corrupt.mkv", "bad")], 201).await;
    assert_eq!(failed["videos"], json!([]));
    assert_eq!(failed["errors"][0]["code"], "invalid_video");
    upload(&app, &[("large.mp4", &"x".repeat(5000))], 413).await;
    assert_eq!(
        fs::read_dir(f.config.engine.data_dir.join("videos"))
            .unwrap()
            .count(),
        1
    );
}

#[tokio::test]
async fn health_sse_and_spa() {
    let f = Fixture::new();
    fs::create_dir(&f.config.frontend_dir).unwrap();
    fs::write(f.config.frontend_dir.join("index.html"), "app").unwrap();
    let app = f.app().await;
    assert_eq!(
        request(&app, "GET", "/api/health", Value::Null, 200).await,
        json!({"status":"ok","rtsp_healthy":true})
    );
    let page = app
        .clone()
        .oneshot(Request::get("/library").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(&to_bytes(page.into_body(), 10).await.unwrap()[..], b"app");
    let sse = app
        .clone()
        .oneshot(Request::get("/api/events").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(sse.status(), StatusCode::OK);
    let mut events = sse.into_body().into_data_stream();
    let initial = tokio::time::timeout(Duration::from_secs(1), events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let event = std::str::from_utf8(&initial).unwrap();
    assert!(event.contains("event: status") && event.contains("data: []"));
    f.import(&app).await;
    let next = tokio::time::timeout(Duration::from_secs(3), events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(std::str::from_utf8(&next).unwrap().contains("camera-01"));
}

#[tokio::test]
async fn preview_proxies_only_known_camera_resources() {
    use axum::{
        http::{HeaderMap, Uri},
        routing::get,
    };
    let mut f = Fixture::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    f.config.engine.hls_port = Some(listener.local_addr().unwrap().port());
    let upstream = Router::new().route(
        "/camera-01/live/part.m4s",
        get(|uri: Uri, headers: HeaderMap| async move {
            assert_eq!(uri.query(), Some("_HLS_msn=10"));
            assert_eq!(headers["range"], "bytes=2-4");
            (
                StatusCode::PARTIAL_CONTENT,
                [("content-range", "bytes 2-4/6")],
                "abc",
            )
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let app = f.app().await;
    assert_eq!(
        f.import(&app).await["videos"][0]["stream"]["preview_url"],
        "/api/preview/camera-01/index.m3u8"
    );
    for path in [
        "camera-02/index.m3u8",
        "camera-01/%2e%2e/file.mp4",
        "camera-01/http:%2F%2Fevil.mp4",
        "camera-01/secret.txt",
    ] {
        let response = request(
            &app,
            "GET",
            &format!("/api/preview/{path}"),
            Value::Null,
            404,
        )
        .await;
        assert_eq!(response["error"]["code"], "not_found");
    }
    let req = Request::get("/api/preview/camera-01/live/part.m4s?_HLS_msn=10")
        .header("range", "bytes=2-4")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()["content-range"], "bytes 2-4/6");
    assert_eq!(
        &to_bytes(response.into_body(), 10).await.unwrap()[..],
        b"abc"
    );
    task.abort();
}
