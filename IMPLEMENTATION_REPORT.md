# StreamLab Implementation Report

## 1. Architecture Summary

StreamLab is a standalone native Rust application (`streamlab-server`) that embeds a compiled React + TypeScript + Tailwind CSS + shadcn/ui frontend and manages a single MediaMTX RTSP server alongside independent FFmpeg publishers.

- **`crates/streamlab-core`**: Shared domain types (`Video`, `VideoMetadata`, `Stream`, `RuntimeStatus`, `StreamState`, `PublishMode`, `StreamSpec`, `EngineConfig`) and the asynchronous `StreamingEngine` trait.
- **`crates/streamlab-streaming`**: Owns the MediaMTX process, dynamic YAML configuration, Control API v3 health/status/reader polling, supervised continuous FFmpeg publishers (`-re -stream_loop -1` with stream-copy by default), on-demand hook publishing, bounded SHA-256 cached compatibility conversion (`h264_videotoolbox` on macOS with `libx264` fallback), and orphan-free process group cleanup.
- **`crates/streamlab-server`**: Axum HTTP API + embedded production SPA (`frontend/dist`), SQLite persistence (`data/streamlab.db`) with monotonic non-reused IDs and immutable `camera-{:02}` paths, streaming multipart uploads directly to disk, FFprobe metadata extraction, FFmpeg JPEG thumbnails, server-side directory import, per-camera serialized lifecycle operations, SSE (`GET /api/events`) status snapshots, loopback HLS preview reverse proxy (`/api/preview/{camera}/{resource}`), network interface detection, and graceful `SIGINT`/`SIGTERM` shutdown.
- **`frontend/`**: Vite + React 19 + TypeScript + Tailwind CSS + shadcn/ui dashboard with drag-and-drop multi-file upload, upload progress, search/filtering, bulk start/stop, copy individual/all RTSP URLs, JSON/CSV export, explicit on-click HLS preview (`hls.js` with native fallback), stream details/settings, rename, delete confirmation, network configuration, and light/dark themes.
- **`tests/` & `scripts/`**: Deterministic FFmpeg fixture generator, Python stdlib real-media RTSP integration suite (FFmpeg + GStreamer), Playwright E2E browser suite, 1/5/10/20-stream benchmark harness, dependency checker, macOS installer, Docker/Compose deployment files, and native release packager.

## 2. Worker Contributions

All four remote T3 workers executed concurrently on isolated branches and delivered PRs merged into `main`:

| Worker | Host | Branch | Pull Request | Scope |
| --- | --- | --- | --- | --- |
| Orchestrator | Local Mac (Apple M4, 24 GiB) | `main` | Bootstrap `5161a9d` + integration | Workspace contracts, OpenAPI spec, local compilation, PR review/merges, HLS & Rust integration fixes, full QA & benchmarking |
| Worker 1 | `lagelufm` | `feat/backend-api` | [PR #2](https://github.com/Popoola-Opeyemi/streamlab/pull/2) | `crates/streamlab-server/` (Axum API, SQLite, uploads, import, SSE, HLS proxy, embedded SPA, API tests) |
| Worker 2 | `signmepros` | `feat/streaming-engine` | [PR #1](https://github.com/Popoola-Opeyemi/streamlab/pull/1) | `crates/streamlab-streaming/` (MediaMTX lifecycle, FFmpeg publishers, on-demand hooks, conversion cache, unit tests) |
| Worker 3 | `sooblaw` | `feat/frontend` | [PR #3](https://github.com/Popoola-Opeyemi/streamlab/pull/3) | `frontend/` (React + shadcn/ui dashboard, dialogs, HLS preview, SSE live updates, Vitest tests) |
| Worker 4 | `spplashfm1055` | `feat/testing-deployment` | [PR #4](https://github.com/Popoola-Opeyemi/streamlab/pull/4) | `tests/`, `scripts/`, `Makefile`, `Dockerfile`, `docker-compose.yml`, `README.md` |

### Integration Fixes Applied on Mac
1. **`crates/streamlab-server/src/api.rs` & `preview.rs`**: Fixed borrowed iterator lifetime in `futures_stream::iter` for `Send` Axum handlers and updated `StatusCode::REQUESTED_RANGE_NOT_SATISFIABLE` to `StatusCode::RANGE_NOT_SATISFIABLE`.
2. **HLS Preview End-to-End Fix**:
   - `crates/streamlab-server/src/preview.rs`: Followed MediaMTX v1.22.1's same-camera loopback `302 Found` (`?cookieCheck=1`) redirect safely.
   - `crates/streamlab-streaming/src/media_mtx.rs`: Added `{"action": "read"}` to the loopback `authInternalUsers` entry and set `hlsVariant: "mpegts"` for universal browser compatibility.
   - `frontend/src/components/preview.tsx`: Preferred `hls.js` whenever `Hls.isSupported()` is true (Chrome on macOS reports `"maybe"` for `canPlayType("application/vnd.apple.mpegurl")` despite requiring MSE/`hls.js`), falling back to native HLS only when MSE is unavailable.

## 3. Implemented Features

- Multi-file drag-and-drop and button uploads streamed directly to disk (MP4, MOV, MKV, AVI, WebM) with per-file validation and partial-failure reporting.
- Automatic, immutable, persistent `camera-{:02}` RTSP paths backed by SQLite across application restarts.
- Individual start, stop, restart, rename, details/settings, on-click HLS preview, and delete controls, plus Start All / Stop All and Copy All / JSON / CSV URL export.
- Continuous real-time looping (`-re -stream_loop -1`) with H.264/H.265 stream copy by default (`video_copy: true`), video-only and audio+video support, optional AAC conversion, on-demand publishing (`waiting_for_clients` → `streaming`), and cached VideoToolbox/libx264 compatibility conversion.
- Live SSE stream status updates (`/api/events`) with polling fallback, detected LAN network interface selection, loopback-only MediaMTX Control API and HLS server, and zero-orphan graceful shutdown.

## 4. Test Results (Local Mac — Apple M4, macOS 27.2.1 arm64)

| Suite | Command | Result | Details |
| --- | --- | --- | --- |
| Rust formatting & lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets` | **PASS** | 0 warnings, 0 formatting issues |
| Rust unit & API tests | `cargo test --workspace` | **PASS (17/17)** | 9 `streamlab-streaming` unit, 2 `streamlab-server` unit, 6 `streamlab-server` API integration |
| Frontend build & Vitest | `cd frontend && bun run build && bun run test` | **PASS (13/13)** | `tsc --noEmit`, Vite bundle, 13 React Testing Library tests |
| Real-media RTSP integration | `python3 tests/integration/run_integration.py` | **PASS (7/7, 67.4s)** | 10 concurrent decoders (FFmpeg + GStreamer), HEVC copy, VP9 conversion + cache reuse, loop boundaries, multi-reader, on-demand, SSE, subprocess recovery, restart persistence, missing deps |
| Playwright E2E (Chrome) | `npm --prefix tests/e2e test` | **PASS (3/3, 9.2s)** | Multi-camera UI, partial upload failure, start/stop/restart, clipboard copy, live decoded HLS `<video>` frames, rename & network settings persistence |
| Argus GStreamer compatibility | `gst-launch-1.0 -e rtspsrc location=<url> protocols=tcp latency=100 ! rtph264depay ! h264parse ! avdec_h264 ! identity eos-after=25 ! fakesink` | **PASS (rc=0, 0.97s)** | Verified against `../Argus/crates/argus-camera/src/native.rs` `rtspsrc protocols=tcp` ingest pattern without modifying Argus |
| Release packaging | `./scripts/package-release.sh` | **PASS** | Built `dist/streamlab-0.1.0-darwin-arm64.tar.gz` (3.6 MiB) with embedded UI |

## 5. Concurrent Streaming Benchmark Results

Measured on macOS arm64 (Apple M4, 10 logical CPUs) with `scripts/benchmark.py --counts 1 5 10 20 --modes copy conversion`, sampling steady state for 20 seconds per case across `streamlab-server`, `mediamtx`, and all managed `ffmpeg` publisher processes (excluding external decoder processes):

| Mode | Streams | Decoded | Ready p95 (s) | First Frame p95 (s) | Attach p95 (s) | Steady Mean CPU (%) | Steady Peak RSS (MiB) | In (Mbps) | Out (Mbps) | Errors | Restarts | Decode Failures | Stop (s) | Clean Shutdown |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| copy | 1 | 1/1 | 0.42 | 1.62 | 1.20 | 1.74 | 69.78 | 0.83 | 0.83 | 0 | 0 | 0 | 0.08 | yes |
| conversion | 1 | 1/1 | 0.62 | 1.71 | 1.09 | 2.61 | 71.92 | 4.35 | 4.35 | 0 | 0 | 0 | 0.08 | yes |
| copy | 5 | 5/5 | 0.42 | 1.62 | 1.20 | 6.32 | 144.52 | 4.14 | 4.14 | 0 | 0 | 0 | 0.20 | yes |
| conversion | 5 | 5/5 | 1.64 | 2.78 | 1.14 | 8.12 | 145.80 | 21.74 | 21.74 | 0 | 0 | 0 | 0.12 | yes |
| copy | 10 | 10/10 | 0.47 | 1.67 | 1.24 | 11.38 | 228.80 | 8.29 | 8.29 | 0 | 0 | 0 | 0.27 | yes |
| conversion | 10 | 10/10 | 2.69 | 3.87 | 1.18 | 11.54 | 235.09 | 43.51 | 43.51 | 0 | 0 | 0 | 0.28 | yes |
| copy | 20 | 20/20 | 0.57 | 1.73 | 1.22 | 19.40 | 408.08 | 16.60 | 16.60 | 0 | 0 | 0 | 0.49 | yes |
| conversion | 20 | 20/20 | 4.96 | 6.08 | 1.19 | 18.63 | 393.19 | 87.06 | 87.06 | 0 | 0 | 0 | 0.38 | yes |

Key takeaways:
- **10 concurrent stream-copy cameras** use **11.38% total CPU** (across 10 logical cores) and **228.80 MiB peak RSS**, reaching ready state in **0.47s p95** with **0 errors and 0 restarts**.
- **20 concurrent stream-copy cameras** scale cleanly to **19.40% CPU** and **408.08 MiB peak RSS** with **0 decode failures** and **0.49s** stop-all cleanup.
- Cached compatibility conversion (`vp9-sample.webm` → H.264 MP4 via VideoToolbox) runs once per source and then streams via copy at steady-state CPU nearly identical to native H.264 copy.

## 6. Known Limitations

- **Platform verification**: macOS (Apple Silicon, arm64) is fully verified end-to-end. Linux, Windows, and Docker Compose configurations are documented and provided, but have not been runtime-verified on those platforms.
- **Process RSS accounting**: `ps`-based RSS sums across processes can double-count shared memory pages between MediaMTX and FFmpeg instances (actual physical memory footprint is equal or lower).
- **LAN streaming opt-in**: By default, StreamLab binds HTTP and RTSP to `127.0.0.1`. For LAN Argus clients, launch with `STREAMLAB_RTSP_HOST=0.0.0.0` and select the desired LAN interface in Network Settings.

## 7. Installation & Startup Instructions

### Verified macOS Quick Start
```bash
./scripts/install-macos.sh   # Installs ffmpeg, mediamtx, bun, gstreamer via Homebrew
./scripts/check-deps.sh      # Verifies all required binaries
make build                   # Builds frontend/dist and embeds it in target/release/streamlab-server
make run                     # Starts Web UI on http://127.0.0.1:8080 and RTSP on rtsp://127.0.0.1:8554
```

For LAN access from another machine running Argus:
```bash
STREAMLAB_RTSP_HOST=0.0.0.0 make run
```

## 8. Example RTSP URLs

After uploading ten videos, StreamLab generates stable URLs:
```text
rtsp://127.0.0.1:8554/camera-01
rtsp://127.0.0.1:8554/camera-02
rtsp://127.0.0.1:8554/camera-03
...
rtsp://127.0.0.1:8554/camera-10
```
With LAN mode (`STREAMLAB_RTSP_HOST=0.0.0.0`) and a selected LAN IP in Settings:
```text
rtsp://<your-lan-ip>:8554/camera-01
```

## 9. Pull Requests & Commit References

- Bootstrap contracts: `5161a9d`
- [PR #1 — Streaming Engine (`feat/streaming-engine`)](https://github.com/Popoola-Opeyemi/streamlab/pull/1) — merged at `560bcf0`
- [PR #2 — Backend API & SQLite (`feat/backend-api`)](https://github.com/Popoola-Opeyemi/streamlab/pull/2) — merged at `41b1612`
- [PR #3 — React + shadcn/ui Frontend (`feat/frontend`)](https://github.com/Popoola-Opeyemi/streamlab/pull/3) — merged at `e904b44`
- [PR #4 — Testing, Benchmarks & Deployment (`feat/testing-deployment`)](https://github.com/Popoola-Opeyemi/streamlab/pull/4) — merged at `ef98931`
- Final integration fixes & report: committed on `main` following `ef98931`.
