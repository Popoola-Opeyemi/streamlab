mod cache;
mod demand;
mod media;
mod media_mtx;
mod process;
mod publisher;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex as StatusMutex},
};

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use media_mtx::Control;
use process::Process;
use streamlab_core::{EngineConfig, RuntimeStatus, StreamSpec, StreamState, StreamingEngine};
use tempfile::TempDir;
use tokio::{
    fs,
    sync::{watch, Mutex, Semaphore},
    task::JoinHandle,
};

pub struct Engine {
    settings: Arc<Settings>,
    lifecycle: Mutex<Lifecycle>,
    runtime: TempDir,
}

struct Settings {
    control: Control,
    publish: SocketAddr,
    ffmpeg: PathBuf,
    runtime: PathBuf,
    cache: PathBuf,
    conversions: Semaphore,
}

struct Lifecycle {
    paths: HashMap<String, Entry>,
    generation: u64,
    media_mtx: Option<Process>,
    closed: bool,
}

struct Entry {
    cancel: watch::Sender<()>,
    task: Option<JoinHandle<Result<()>>>,
    status: Arc<StatusMutex<RuntimeStatus>>,
}

impl Engine {
    pub async fn launch(config: EngineConfig) -> Result<Self> {
        let cache = config.data_dir.join("cache");
        fs::create_dir_all(&cache).await?;
        let runtime_root = config.data_dir.join("runtime");
        fs::create_dir_all(&runtime_root).await?;
        let runtime_root = fs::canonicalize(runtime_root).await?;
        let runtime = tempfile::Builder::new()
            .prefix("engine-")
            .tempdir_in(runtime_root)?;
        let (control, media_mtx, publish) = Control::launch(&config, runtime.path()).await?;
        Ok(Self {
            settings: Arc::new(Settings {
                control,
                publish,
                ffmpeg: config.ffmpeg,
                runtime: runtime.path().to_owned(),
                cache,
                conversions: Semaphore::new(
                    config.conversion_jobs.clamp(1, Semaphore::MAX_PERMITS),
                ),
            }),
            lifecycle: Mutex::new(Lifecycle {
                paths: HashMap::new(),
                generation: 0,
                media_mtx: Some(media_mtx),
                closed: false,
            }),
            runtime,
        })
    }
}

#[async_trait]
impl StreamingEngine for Engine {
    async fn healthy(&self) -> bool {
        let alive = {
            let mut lifecycle = self.lifecycle.lock().await;
            !lifecycle.closed
                && lifecycle
                    .media_mtx
                    .as_mut()
                    .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
        };
        alive && self.settings.control.healthy().await
    }

    async fn start(&self, spec: StreamSpec) -> Result<()> {
        validate_path(&spec.path)?;
        let mut lifecycle = self.lifecycle.lock().await;
        if lifecycle.closed {
            bail!("streaming engine has shut down");
        }
        if lifecycle.paths.contains_key(&spec.path) {
            return Ok(());
        }

        let generation = lifecycle.generation;
        lifecycle.generation += 1;
        let path = spec.path.clone();
        let status = Arc::new(StatusMutex::new(RuntimeStatus {
            state: StreamState::Starting,
            ..RuntimeStatus::default()
        }));
        let (cancel, cancelled) = watch::channel(());
        let task = tokio::spawn(publisher::run(
            self.settings.clone(),
            spec,
            generation,
            cancelled,
            status.clone(),
        ));
        lifecycle.paths.insert(
            path,
            Entry {
                cancel,
                task: Some(task),
                status,
            },
        );
        Ok(())
    }

    async fn stop(&self, path: &str) -> Result<()> {
        let mut lifecycle = self.lifecycle.lock().await;
        let Some(entry) = lifecycle.paths.get_mut(path) else {
            return Ok(());
        };
        let retry_cleanup = entry.task.is_none();
        let result = entry.cancel_and_wait().await;
        // Keep the entry until removal finishes so a concurrent start cannot
        // accidentally inherit a path configuration from the old generation.
        let media_exited = match lifecycle.media_mtx.as_mut() {
            Some(media) => media.try_wait()?.is_some(),
            None => true,
        };
        if (retry_cleanup || result.is_err()) && !media_exited {
            self.settings.control.delete(path).await?;
        }
        lifecycle.paths.remove(path);
        result
    }

    async fn status(&self, path: &str) -> RuntimeStatus {
        let lifecycle = self.lifecycle.lock().await;
        lifecycle
            .paths
            .get(path)
            .map(|entry| entry.status.lock().unwrap().clone())
            .unwrap_or_default()
    }

    async fn shutdown(&self) -> Result<()> {
        let mut lifecycle = self.lifecycle.lock().await;
        lifecycle.closed = true;
        for entry in lifecycle.paths.values() {
            entry.cancel();
        }
        let mut result = Ok(());
        for entry in lifecycle.paths.values_mut() {
            if let Err(error) = entry.cancel_and_wait().await {
                result = Err(error);
            }
        }
        if let Some(media) = lifecycle.media_mtx.as_mut() {
            media.terminate().await.context("could not reap MediaMTX")?;
            lifecycle.media_mtx = None;
        }
        lifecycle.paths.clear();
        // Retain ownership of the temporary directory until the engine is dropped.
        // Removing it here also cleans runtime files if the server keeps the handle.
        if let Err(error) = fs::remove_dir_all(self.runtime.path()).await {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error).context("could not remove the MediaMTX runtime directory");
            }
        }
        result
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Dropping Process kills MediaMTX. Abort detached supervisors so
        // their kill_on_drop child handles are released as well.
        for entry in self.lifecycle.get_mut().paths.values() {
            if let Some(task) = &entry.task {
                task.abort();
            }
        }
    }
}

impl Entry {
    fn cancel(&self) {
        self.status.lock().unwrap().state = StreamState::Stopping;
        self.cancel.send_replace(());
    }

    async fn cancel_and_wait(&mut self) -> Result<()> {
        self.cancel();
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let result = task.await.context("publisher task failed");
        self.task = None;
        result?
    }
}

fn validate_path(path: &str) -> Result<()> {
    let suffix = path.strip_prefix("camera-").unwrap_or_default();
    if suffix.len() < 2 || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        bail!("invalid assigned camera path: {path}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_path;

    #[test]
    fn accepts_backend_camera_paths() {
        for path in ["camera-01", "camera-10", "camera-10000"] {
            assert!(validate_path(path).is_ok());
        }
        for path in [
            "camera-1",
            "camera-00/preview",
            "camera-01?query",
            "../camera-01",
            "camera-０１",
        ] {
            assert!(validate_path(path).is_err());
        }
    }
}
