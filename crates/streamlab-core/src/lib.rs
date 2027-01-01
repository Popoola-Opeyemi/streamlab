use std::{net::IpAddr, path::PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoMetadata {
    pub duration_seconds: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: Option<String>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Video {
    pub id: i64,
    pub filename: String,
    pub camera_name: String,
    pub metadata: VideoMetadata,
    pub thumbnail_url: Option<String>,
    pub stream: Stream,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishMode {
    #[default]
    Continuous,
    OnDemand,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamState {
    #[default]
    Stopped,
    Starting,
    WaitingForClients,
    Streaming,
    Stopping,
    Error,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub state: StreamState,
    pub readers: u32,
    pub error: Option<String>,
    pub restarts: u32,
    pub video_copy: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stream {
    pub id: i64,
    pub path: String,
    pub rtsp_url: String,
    pub local_rtsp_url: String,
    pub preview_url: Option<String>,
    pub mode: PublishMode,
    pub compatibility_conversion: bool,
    pub convert_audio: bool,
    #[serde(flatten)]
    pub runtime: RuntimeStatus,
}

#[derive(Debug, Clone)]
pub struct StreamSpec {
    pub path: String,
    pub input: PathBuf,
    pub metadata: VideoMetadata,
    pub mode: PublishMode,
    pub compatibility_conversion: bool,
    pub convert_audio: bool,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub mediamtx: PathBuf,
    pub ffmpeg: PathBuf,
    pub rtsp_host: IpAddr,
    pub rtsp_port: u16,
    pub control_port: u16,
    pub hls_port: Option<u16>,
    pub conversion_jobs: usize,
}

#[async_trait]
pub trait StreamingEngine: Send + Sync {
    async fn healthy(&self) -> bool;
    async fn start(&self, spec: StreamSpec) -> anyhow::Result<()>;
    async fn stop(&self, path: &str) -> anyhow::Result<()>;
    async fn status(&self, path: &str) -> RuntimeStatus;
    async fn shutdown(&self) -> anyhow::Result<()>;
}
