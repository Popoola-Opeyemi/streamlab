# StreamLab architecture

Axum serves a React UI and JSON API. SQLite stores camera settings and metadata. Each uploaded video is stored under an application-assigned key outside the public UI. The server provides immutable camera paths and uses the streaming engine trait for lifecycle operations. One MediaMTX process serves all RTSP paths. Independent FFmpeg processes publish at real time, using stream copy for compatible codecs.

## Configuration

| Environment variable | Default |
| --- | --- |
| STREAMLAB_HTTP_HOST | 127.0.0.1 |
| STREAMLAB_HTTP_PORT | 8080 |
| STREAMLAB_RTSP_HOST | 127.0.0.1 |
| STREAMLAB_RTSP_PORT | 8554 |
| STREAMLAB_CONTROL_PORT | 9997, loopback only |
| STREAMLAB_HLS_PORT | 8888, loopback only, use 0 to disable |
| STREAMLAB_DATA_DIR | ./data |
| STREAMLAB_FFMPEG | ffmpeg |
| STREAMLAB_FFPROBE | ffprobe |
| STREAMLAB_MEDIAMTX | mediamtx |
| STREAMLAB_CONVERSION_JOBS | 1 |
| STREAMLAB_IMPORT_DIR | ./data/import |
| STREAMLAB_MAX_UPLOAD_BYTES | 10737418240 per request |

An operator can explicitly set STREAMLAB_RTSP_HOST to 0.0.0.0 for IPv4 LAN viewers. Select a detected local IP in Settings for the displayed RTSP URLs. The UI and control API continue to bind to loopback by default. Advertised addresses do not change the listener binding.

## Storage

- `data/streamlab.db` stores metadata, settings and monotonic numeric IDs.
- `data/videos/` stores uploaded or imported source files under generated names.
- `data/thumbnails/` stores generated images.
- `data/cache/` stores reusable converted media.
- `data/runtime/` stores transient engine configuration and runtime files.
- `data/import/` is the default server-side directory for imports.

The database ID is shared by each video and its stream. IDs are never reused. A camera path is generated as `camera-{:02}`, with a minimum width of two digits. Renaming does not change the path. Publishing is stopped after a server restart. Configurations and URLs survive restart.
