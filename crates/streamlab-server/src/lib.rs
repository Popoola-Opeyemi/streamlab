mod api;
mod config;
mod db;
mod errors;
mod frontend;
mod media;
mod preview;

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use anyhow::{Context, Result};
use axum::{
    extract::DefaultBodyLimit,
    routing::{get, post},
    Router,
};
use streamlab_core::{Stream, StreamingEngine, Video};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tower_http::trace::TraceLayer;

pub use config::ServerConfig;

use db::{Record, Store};
use errors::{ApiError, ApiResult};

type App = Arc<AppState>;

pub struct AppState {
    config: ServerConfig,
    store: Store,
    engine: Arc<dyn StreamingEngine>,
    hls: reqwest::Client,
    cameras: Mutex<HashMap<i64, Weak<AsyncMutex<()>>>>,
    media_jobs: Semaphore,
    tasks: TaskTracker,
    shutdown: CancellationToken,
}

impl AppState {
    pub async fn new(config: ServerConfig, engine: Arc<dyn StreamingEngine>) -> Result<Arc<Self>> {
        config.prepare().await?;
        let store = Store::open(&config.engine.data_dir.join("streamlab.db")).await?;
        let hls = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(30))
            .build()
            .context("build HLS proxy client")?;
        let server = Arc::new(Self {
            config,
            store,
            engine,
            hls,
            cameras: Mutex::new(HashMap::new()),
            media_jobs: Semaphore::new(1),
            tasks: TaskTracker::new(),
            shutdown: CancellationToken::new(),
        });
        match server.store.pending_deletions().await {
            Ok(keys) => {
                for key in keys {
                    server.cleanup_deleted_media(&key).await;
                }
            }
            Err(error) => tracing::warn!(?error, "could not read pending media deletions"),
        }
        Ok(server)
    }

    pub fn router(self: &Arc<Self>) -> Router {
        let frontend = &self.config.frontend_dir;
        let routes = Router::new()
            .route("/api/health", get(api::health))
            .route(
                "/api/videos",
                get(api::videos)
                    .post(media::upload)
                    .layer(DefaultBodyLimit::max(self.config.max_upload_bytes)),
            )
            .route("/api/videos/import", post(media::import))
            .route(
                "/api/videos/{id}",
                get(api::video)
                    .patch(api::update_video)
                    .delete(api::delete_video),
            )
            .route("/api/videos/{id}/thumbnail", get(api::thumbnail))
            .route("/api/streams", get(api::streams))
            .route("/api/streams/{id}", get(api::stream))
            .route("/api/streams/{id}/start", post(api::start))
            .route("/api/streams/{id}/stop", post(api::stop))
            .route("/api/streams/{id}/restart", post(api::restart))
            .route("/api/streams/start-all", post(api::start_all))
            .route("/api/streams/stop-all", post(api::stop_all))
            .route(
                "/api/settings",
                get(api::settings).patch(api::update_settings),
            )
            .route("/api/events", get(api::events))
            .route("/api/preview/{camera}/{*resource}", get(preview::get))
            .route("/api", get(api_not_found))
            .route("/api/{*rest}", get(api_not_found))
            .method_not_allowed_fallback(api_method_not_allowed)
            .layer(TraceLayer::new_for_http())
            .with_state(self.clone());
        if frontend.join("index.html").is_file() {
            use tower_http::services::{ServeDir, ServeFile};
            routes.fallback_service(
                ServeDir::new(frontend).fallback(ServeFile::new(frontend.join("index.html"))),
            )
        } else {
            routes.fallback(frontend::serve)
        }
    }

    pub fn begin_shutdown(&self) {
        self.shutdown.cancel();
    }

    pub async fn finish_shutdown(&self) -> Result<()> {
        self.tasks.close();
        match tokio::time::timeout(Duration::from_secs(15), self.tasks.wait()).await {
            Ok(()) => {}
            Err(_) => tracing::warn!("timed out draining backend operations"),
        }
        self.engine.shutdown().await
    }

    async fn advertised_host(&self) -> ApiResult<IpAddr> {
        let bind_host = self.config.engine.rtsp_host;
        let default = if bind_host.is_unspecified() {
            self.loopback()
        } else {
            bind_host
        };
        Ok(self.store.advertised_host().await?.unwrap_or(default))
    }

    fn loopback(&self) -> IpAddr {
        match self.config.engine.rtsp_host {
            IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
            IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
        }
    }

    fn video_dir(&self) -> PathBuf {
        self.config.engine.data_dir.join("videos")
    }

    fn thumbnail_dir(&self) -> PathBuf {
        self.config.engine.data_dir.join("thumbnails")
    }

    async fn camera_lock(&self, id: i64) -> OwnedMutexGuard<()> {
        let camera = {
            let mut cameras = self
                .cameras
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            cameras.retain(|_, mutex| mutex.strong_count() > 0);
            if let Some(mutex) = cameras.get(&id).and_then(Weak::upgrade) {
                mutex
            } else {
                let mutex = Arc::new(AsyncMutex::new(()));
                cameras.insert(id, Arc::downgrade(&mutex));
                mutex
            }
        };
        camera.lock_owned().await
    }

    async fn cleanup_deleted_media(&self, key: &str) {
        let mut complete = true;
        for path in [
            self.video_dir().join(key),
            self.thumbnail_dir().join(format!("{key}.jpg")),
        ] {
            if let Err(error) = tokio::fs::remove_file(&path).await {
                if error.kind() != std::io::ErrorKind::NotFound {
                    complete = false;
                    tracing::warn!(%error, path = %path.display(), "could not remove deleted media");
                }
            }
        }
        if complete {
            if let Err(error) = self.store.finish_deletion(key).await {
                tracing::warn!(?error, "could not clear pending media deletion");
            }
        }
    }

    async fn stream(&self, video: &Record, host: IpAddr) -> Stream {
        let path = video.path.clone();
        let port = self.config.engine.rtsp_port;
        Stream {
            id: video.id,
            rtsp_url: format!("rtsp://{}/{path}", std::net::SocketAddr::new(host, port)),
            local_rtsp_url: format!(
                "rtsp://{}/{path}",
                std::net::SocketAddr::new(self.loopback(), port)
            ),
            preview_url: self
                .config
                .engine
                .hls_port
                .map(|_| format!("/api/preview/{path}/index.m3u8")),
            mode: video.mode,
            compatibility_conversion: video.compatibility_conversion,
            convert_audio: video.convert_audio,
            runtime: self.engine.status(&path).await,
            path,
        }
    }

    async fn video(&self, record: &Record, host: IpAddr) -> ApiResult<Video> {
        Ok(Video {
            id: record.id,
            filename: record.filename.clone(),
            camera_name: record.camera_name.clone(),
            metadata: record.metadata.clone(),
            thumbnail_url: Some(format!("/api/videos/{}/thumbnail", record.id)),
            stream: self.stream(record, host).await,
        })
    }
}

async fn api_not_found() -> ApiError {
    ApiError::not_found()
}

async fn api_method_not_allowed() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "This request method is unavailable for the route",
    )
}

pub fn router(state: Arc<AppState>) -> Router {
    state.router()
}
