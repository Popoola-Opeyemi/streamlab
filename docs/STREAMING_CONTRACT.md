# Streaming engine contract

The shared Rust types and asynchronous trait live in streamlab-core. The streaming crate exposes an engine with `pub async fn launch(config: EngineConfig) -> anyhow::Result<Engine>` as an associated constructor on `Engine`. Server code imports `streamlab_streaming::Engine`.

- Start and stop are idempotent. Concurrent operations on the same path must be serialized. The server serializes restart and other API operations per camera so that a restart is one stop/start operation.
- Start accepts the request and can return before the stream is ready. Failed background work updates status with an actionable error. Stop completes once publication has been canceled and resources are reaped.
- The state is stopped, starting, waiting_for_clients, streaming, stopping, or error. On demand, waiting_for_clients means armed and waiting for a request. Streaming means the Control API reports the path available, even with zero readers. Readers is the observed count from the MediaMTX API. An absent path with no enabled publisher is stopped.
- RTSP publishes through loopback using TCP. MediaMTX control and, when enabled, HLS listen on loopback. The HTTP server proxies HLS under /api/preview/{path}/... for browser playback. Preview should connect only on explicit user action.
- Publish mode and compatibility flags are persistent. Optional compatibility conversion uses reusable cache files and bounded conversion concurrency. Logs, process retries and shutdown must be bounded.
- The engine only handles paths assigned by the backend. It owns every MediaMTX and FFmpeg process it starts and must kill and reap them during stop or shutdown.
