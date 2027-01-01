use anyhow::{ensure, Result};
use std::{env, net::IpAddr, path::PathBuf, str::FromStr};
use streamlab_core::EngineConfig;

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub http_host: IpAddr,
    pub http_port: u16,
    pub engine: EngineConfig,
    pub ffprobe: PathBuf,
    pub import_dir: PathBuf,
    pub frontend_dir: PathBuf,
    pub max_upload_bytes: usize,
}

fn value<T: FromStr>(name: &str, default: T) -> Result<T> {
    let key = format!("STREAMLAB_{name}");
    match env::var(&key) {
        Ok(raw) => raw.parse().map_err(|_| anyhow::anyhow!("Invalid {key}")),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(e) => Err(e.into()),
    }
}

impl ServerConfig {
    pub async fn prepare(&self) -> Result<()> {
        for dir in ["videos", "thumbnails", "cache", "runtime"] {
            tokio::fs::create_dir_all(self.engine.data_dir.join(dir)).await?;
        }
        tokio::fs::create_dir_all(&self.import_dir).await?;
        Ok(())
    }

    pub fn from_env() -> Result<Self> {
        let data_dir: PathBuf = value("DATA_DIR", "./data".into())?;
        let hls = value("HLS_PORT", 8888u16)?;
        let conversion_jobs = value("CONVERSION_JOBS", 1)?;
        ensure!(
            conversion_jobs > 0,
            "STREAMLAB_CONVERSION_JOBS must be positive"
        );
        Ok(Self {
            http_host: value("HTTP_HOST", IpAddr::from([127, 0, 0, 1]))?,
            http_port: value("HTTP_PORT", 8080)?,
            import_dir: value("IMPORT_DIR", data_dir.join("import"))?,
            frontend_dir: value("FRONTEND_DIR", "frontend/dist".into())?,
            max_upload_bytes: value(
                "MAX_UPLOAD_BYTES",
                10_737_418_240u64.try_into().unwrap_or(usize::MAX),
            )?,
            ffprobe: value("FFPROBE", "ffprobe".into())?,
            engine: EngineConfig {
                data_dir,
                conversion_jobs,
                rtsp_host: value("RTSP_HOST", IpAddr::from([127, 0, 0, 1]))?,
                rtsp_port: value("RTSP_PORT", 8554)?,
                control_port: value("CONTROL_PORT", 9997)?,
                hls_port: (hls != 0).then_some(hls),
                ffmpeg: value("FFMPEG", "ffmpeg".into())?,
                mediamtx: value("MEDIAMTX", "mediamtx".into())?,
            },
        })
    }
}
