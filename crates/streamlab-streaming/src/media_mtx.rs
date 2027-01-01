use std::{
    env,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener},
    path::Path,
    time::Duration,
};

use anyhow::{bail, Context, Result};
use reqwest::{Client, Method, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use streamlab_core::EngineConfig;
use tokio::{fs, process::Command, time};

use crate::process::Process;

pub(crate) struct Control {
    client: Client,
    base: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PathStatus {
    #[serde(default)]
    pub ready: Option<bool>,
    #[serde(default)]
    online: bool,
    available: Option<bool>,
    #[serde(default)]
    readers: Option<Vec<serde::de::IgnoredAny>>,
    #[serde(default)]
    reader_count: u32,
    pub inbound_bytes: Option<u64>,
    bytes_received: Option<u64>,
}

impl PathStatus {
    pub fn streaming(&self) -> bool {
        self.ready
            .unwrap_or(self.online && self.available.unwrap_or(true))
    }

    pub fn readers(&self) -> u32 {
        self.readers
            .as_ref()
            .map_or(self.reader_count, |r| r.len() as u32)
    }

    pub fn bytes(&self) -> Option<u64> {
        self.inbound_bytes.or(self.bytes_received)
    }
}

impl Control {
    pub(crate) async fn launch(
        config: &EngineConfig,
        dir: &Path,
    ) -> Result<(Self, Process, SocketAddr)> {
        let rtsp = SocketAddr::new(config.rtsp_host, config.rtsp_port);
        let publish = if rtsp.ip().is_loopback() {
            rtsp
        } else if rtsp.ip().is_unspecified() {
            SocketAddr::new(
                match rtsp.ip() {
                    IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                    IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
                },
                rtsp.port(),
            )
        } else {
            bail!(
                "RTSP host must be loopback or a wildcard so FFmpeg can publish through loopback"
            );
        };
        let control = SocketAddr::from((Ipv4Addr::LOCALHOST, config.control_port));
        let hls = config
            .hls_port
            .filter(|port| *port != 0)
            .map(|port| SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        // Hold every preflight listener together to catch overlapping addresses.
        let listeners = [Some(rtsp), Some(control), hls]
            .into_iter()
            .flatten()
            .map(|address| {
                if address.port() == 0 {
                    bail!("MediaMTX RTSP and Control API ports must be nonzero");
                }
                TcpListener::bind(address)
                    .with_context(|| format!("MediaMTX cannot listen on {address}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let settings = configuration(rtsp, control, hls);
        let file = dir
            .parent()
            .context("missing runtime root")?
            .join("mediamtx.yml");
        fs::write(&file, serde_json::to_vec_pretty(&settings)?).await?;
        #[cfg(unix)]
        fs::write(
            dir.join("demand.sh"),
            b"exec 3>\"$1\"\nwhile printf x >&3; do sleep 1; done\n",
        )
        .await?;

        let api = Self {
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(1))
                .build()?,
            base: format!("http://{control}"),
        };
        let mut command = Command::new(env::current_dir()?.join(&config.mediamtx));
        if config.mediamtx.components().count() == 1 && !config.mediamtx.is_absolute() {
            command = Command::new(&config.mediamtx);
        }
        command.arg(&file).current_dir(dir);
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().starts_with("MTX_") {
                command.env_remove(key);
            }
        }
        drop(listeners);
        let mut child = Process::spawn(&mut command).context("could not launch MediaMTX")?;
        let ready = time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(exit) = child.try_wait()? {
                    bail!("MediaMTX exited ({exit}): {}", child.diagnostic());
                }
                if api.healthy().await && tokio::net::TcpStream::connect(publish).await.is_ok() {
                    if let Some(hls) = hls {
                        if tokio::net::TcpStream::connect(hls).await.is_err() {
                            time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    }
                    return Ok(());
                }
                time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(anyhow::anyhow!(
                "MediaMTX did not become ready: {}",
                child.diagnostic()
            ))
        });
        if let Err(error) = ready {
            child.terminate().await.context("could not reap MediaMTX")?;
            return Err(error);
        }
        Ok((api, child, publish))
    }

    pub(crate) async fn healthy(&self) -> bool {
        self.client
            .get(format!("{}/v3/paths/list", self.base))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .is_ok()
    }

    pub(crate) async fn add(&self, path: &str, hook: Option<String>) -> Result<()> {
        let mut settings = json!({"overridePublisher": false});
        if let Some(hook) = hook {
            settings["runOnDemand"] = Value::String(hook);
            settings["runOnDemandStartTimeout"] = json!("30s");
            settings["runOnDemandRestart"] = json!(true);
            settings["runOnDemandCloseAfter"] = json!("10s");
        }
        self.request(
            Method::POST,
            &format!("/v3/config/paths/add/{path}"),
            Some(settings),
        )
        .await?
        .error_for_status()
        .with_context(|| format!("MediaMTX could not add path {path}"))?;
        Ok(())
    }

    pub(crate) async fn delete(&self, path: &str) -> Result<()> {
        let response = self
            .request(
                Method::DELETE,
                &format!("/v3/config/paths/delete/{path}"),
                None,
            )
            .await?;
        if response.status() != StatusCode::NOT_FOUND {
            response
                .error_for_status()
                .with_context(|| format!("MediaMTX could not remove path {path}"))?;
        }
        Ok(())
    }

    pub(crate) async fn path(&self, path: &str) -> Result<Option<PathStatus>> {
        let response = self
            .request(Method::GET, &format!("/v3/paths/get/{path}"), None)
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(response.error_for_status()?.json().await?))
    }

    async fn request(
        &self,
        method: Method,
        endpoint: &str,
        body: Option<Value>,
    ) -> Result<reqwest::Response> {
        let mut request = self
            .client
            .request(method, format!("{}{endpoint}", self.base));
        if let Some(body) = body {
            request = request.json(&body);
        }
        request
            .send()
            .await
            .with_context(|| format!("MediaMTX Control API request failed for {endpoint}"))
    }
}

fn configuration(rtsp: SocketAddr, control: SocketAddr, hls: Option<SocketAddr>) -> Value {
    json!({
        "logLevel": "warn",
        "logDestinations": ["stdout"],
        "api": true,
        "apiAddress": control.to_string(),
        "rtsp": true,
        "rtspAddress": rtsp.to_string(),
        "rtspTransports": ["tcp", "udp"],
        "rtmp": false,
        "webrtc": false,
        "srt": false,
        "moq": false,
        "hls": hls.is_some(),
        "hlsAddress": hls.unwrap_or_else(|| SocketAddr::from((Ipv4Addr::LOCALHOST, 8888))).to_string(),
        "hlsAlwaysRemux": false,
        "hlsVariant": "lowLatency",
        "hlsMuxerCloseAfter": "10s",
        "authInternalUsers": [
            {"user": "any", "ips": ["127.0.0.0/8", "::1"], "permissions": [
                {"action": "api"}, {"action": "publish"}
            ]},
            {"user": "any", "permissions": [{"action": "read"}]}
        ],
        "paths": {"all_others": {}}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_allows_dynamic_paths_and_loopback_preview() {
        let addr = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let config = configuration(addr(8554), addr(9997), Some(addr(8888)));
        assert_eq!(config["apiAddress"], "127.0.0.1:9997");
        assert_eq!(config["rtspAddress"], "127.0.0.1:8554");
        assert_eq!(config["rtspTransports"], json!(["tcp", "udp"]));
        assert_eq!(config["paths"]["all_others"], json!({}));
        assert_eq!(config["hlsAddress"], "127.0.0.1:8888");
        assert_eq!(configuration(addr(8554), addr(9997), None)["hls"], false);
    }

    #[test]
    fn ready_is_independent_of_reader_count() {
        for (ready, readers) in [(true, 0), (true, 2), (false, 0)] {
            let observed: PathStatus = serde_json::from_value(json!({
                "ready": ready, "readers": vec![json!({}); readers]
            }))
            .unwrap();
            assert_eq!(observed.streaming(), ready);
            assert_eq!(observed.readers(), readers as u32);
        }
    }
}
