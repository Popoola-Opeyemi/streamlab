# StreamLab

StreamLab runs local video files as looping RTSP cameras. Upload or import clips, start their streams, then use the displayed RTSP URLs in Argus, VLC, or another RTSP client. Camera names and publish settings persist in SQLite. Start cameras again after restarting StreamLab.

## Quick start

From the repository root on macOS with Homebrew and Xcode Command Line Tools installed, run

```sh
./scripts/install-macos.sh
make check-deps
make build
make run
```

Open [StreamLab](http://127.0.0.1:8080), click **Upload Videos**, choose one or more clips and start a camera. Copy the RTSP URL from its row. Stop the server with Ctrl+C.

## Architecture

Axum serves the embedded React application, HTTP API and server-sent status events. SQLite stores the catalog and settings. Uploaded files live under generated names in the data directory. Each camera keeps its numeric path through renames and restarts.

One MediaMTX process serves all camera paths. Each active publisher runs FFmpeg at real time and loops its file. H.264 and HEVC video use stream copy. Compatibility conversion creates a reusable H.264 file for formats such as VP9. In on-demand mode, a reader triggers publication and the publisher exits after viewers leave. Browser preview requests HLS through the backend only when opened.

## Install dependencies

Install a current stable Rust toolchain, Node.js 22 LTS with npm, Bun, FFmpeg with FFprobe, and MediaMTX. The media test harness also needs Python 3.10+ and Bash. Install Google Chrome for the browser suite. GStreamer is optional and adds an independent RTSP decoder to the integration suite.

### macOS

```sh
xcode-select --install
# Once the command line tools are installed and Homebrew is on PATH
./scripts/install-macos.sh
```

The installer uses Homebrew for Rust, Bun, Node, FFmpeg, MediaMTX, Python and GStreamer. StreamLab launches its own MediaMTX process while running. A separate MediaMTX service can occupy the same ports. [Homebrew FFmpeg](https://formulae.brew.sh/formula/ffmpeg) · [Homebrew MediaMTX](https://formulae.brew.sh/formula/mediamtx) · [Homebrew GStreamer](https://formulae.brew.sh/formula/gstreamer)

### Linux

On Debian or Ubuntu, install the compiler and media tools.

```sh
sudo apt-get update
sudo apt-get install build-essential pkg-config ffmpeg python3 make
```

Install Rust through [rustup](https://rustup.rs/), install [Node.js 22](https://nodejs.org/en/download) and [Bun](https://bun.sh/docs/installation), and put the [standalone MediaMTX binary](https://mediamtx.org/docs/kickoff/install) for your architecture on `PATH`. For GStreamer decoding, also install `gstreamer1.0-tools`, `gstreamer1.0-plugins-good`, `gstreamer1.0-plugins-bad`, and `gstreamer1.0-libav`.

### Windows

Install [Rust with the MSVC target](https://rustup.rs/), Visual Studio Build Tools with the Desktop development with C++ workload, [Node.js 22](https://nodejs.org/en/download), and [Bun](https://bun.sh/docs/installation). Add the directories containing `ffmpeg.exe`, `ffprobe.exe`, and `mediamtx.exe` to your user `PATH`. Open a new PowerShell for the new `PATH`.

```powershell
Push-Location frontend
bun install --frozen-lockfile
bun run build
Pop-Location
cargo build --release -p streamlab-server
.\target\release\streamlab-server.exe
```

Run a downloaded Windows release from a terminal in its extracted directory. Use WSL2 for the Bash and Python harnesses, and install their dependencies inside WSL2. Use continuous publishing on native Windows. On-demand mode requires Unix.

### Verification status

macOS is the designated host for live integration, browser, and benchmark runs. The QA and deployment changes in this branch received static checks. See the [integration progress](docs/PROGRESS.md) for runtime evidence. Native Linux, native Windows, and Docker Compose builds await runtime verification.

## Development and production

Run `make dev` or use `make dev-api` and `make dev-ui` in separate terminals, then open [http://localhost:5173](http://localhost:5173). Vite proxies `/api` to the local backend. To run the production UI, build the frontend first so the backend can embed it.

```sh
make build
make run
```

Open [http://127.0.0.1:8080](http://127.0.0.1:8080). For a native archive, run `make package` on the target platform. It creates `dist/streamlab-<version>-<os>-<arch>.tar.gz` containing the executable with the UI embedded and these instructions. Install the FFmpeg, FFprobe and MediaMTX runtime tools on the target host. On Windows, the release executable can also be distributed directly with this README.

## Runtime settings

| Environment variable | Default |
| --- | --- |
| `STREAMLAB_HTTP_HOST`, `STREAMLAB_HTTP_PORT` | `127.0.0.1`, `8080` |
| `STREAMLAB_RTSP_HOST`, `STREAMLAB_RTSP_PORT` | `127.0.0.1`, `8554` |
| `STREAMLAB_CONTROL_PORT` | `9997`, loopback only |
| `STREAMLAB_HLS_PORT` | `8888`, loopback only, `0` disables preview |
| `STREAMLAB_DATA_DIR` | `./data` |
| `STREAMLAB_IMPORT_DIR` | `<data-dir>/import` |
| `STREAMLAB_FFMPEG`, `STREAMLAB_FFPROBE`, `STREAMLAB_MEDIAMTX` | `ffmpeg`, `ffprobe`, `mediamtx` |
| `STREAMLAB_MAX_UPLOAD_BYTES` | `10737418240` per request |
| `STREAMLAB_CONVERSION_JOBS` | `1` |
| `STREAMLAB_FRONTEND_DIR` | `frontend/dist` for filesystem assets |
| `STREAMLAB_API_TARGET` | `http://127.0.0.1:8080` for the Vite development proxy |

Set the binary variables to full executable paths if the dependencies live outside `PATH`. Back up the data directory with StreamLab stopped to keep the catalog and media together. Place files in the import directory before using **Import Folder**. Use a different data directory when running another instance.

## VLC and Argus

1. Upload an H.264 MP4 and start its camera. For incompatible video, enable compatibility conversion in camera settings and start again. Conversion can delay the first publication and the result is cached.
2. Copy the camera's RTSP URL. For VLC on the StreamLab host, open **Media → Open Network Stream** or **File → Open Network** on macOS and paste a URL such as `rtsp://127.0.0.1:8554/camera-01`. With the VLC CLI, use `vlc --rtsp-tcp rtsp://127.0.0.1:8554/camera-01`. [MediaMTX VLC playback](https://mediamtx.org/docs/read/vlc)
3. In Argus, add an RTSP camera and paste that camera's URL into the stream/source URL field. Choose TCP transport if available. With on-demand mode, the first Argus or VLC connection starts publication. A subsequent connection to the same URL can start it again after it idles.
4. If Argus runs on another host or inside a container, start StreamLab with `STREAMLAB_RTSP_HOST=0.0.0.0 make run` on macOS or Linux. For PowerShell set `$env:STREAMLAB_RTSP_HOST = '0.0.0.0'` before starting the server. Select the StreamLab machine's reachable LAN IP in Settings, allow TCP port 8554 through its local firewall, and use the resulting LAN URL in Argus. Leave HTTP bound to loopback for local administration. Enable LAN exposure only on a trusted network because viewers can read the exposed streams without credentials.

## Docker Compose

```sh
docker compose up --build -d
docker compose logs -f streamlab
```

Open [http://127.0.0.1:8080](http://127.0.0.1:8080) and use RTSP over TCP. The named volume keeps the catalog, media, conversion cache and import directory across container recreation. Use `docker compose stop` to shut down the application. To import a host file without changing volume permissions, upload it in the UI. [Docker port publishing](https://docs.docker.com/engine/network/port-publishing/)

Set `STREAMLAB_PUBLISH_RTSP_IP` to the Docker host's LAN IP before starting Compose to expose TCP RTSP there. Use the host IP and published port in Argus or VLC, for example `rtsp://192.168.1.10:8554/camera-01`. For an alternate HTTP or RTSP host port, set `STREAMLAB_PUBLISH_HTTP_PORT` or `STREAMLAB_PUBLISH_RTSP_PORT`. These are Compose mapping settings. A displayed URL may still show the container's internal port, which you can replace with the published port for external clients.

## Test and benchmark

On the test host, run `make build` before the suites. `STREAMLAB_TEST_BIN` can select another release binary. Run the suites sequentially with other native MediaMTX instances stopped. Each suite uses a fresh data directory and dynamic TCP media and control ports. MediaMTX also opens its default RTP and RTCP UDP ports. The browser suite uses HTTP port 18080 by default. Set `STREAMLAB_BROWSER_PORT` to choose another.

```sh
make test                 # or make test-rust / make test-frontend
make test-integration
make e2e-install
make test-e2e
make benchmark
```

Use `make fixtures` to generate four-second test clips in `tests/fixtures`. FFmpeg needs the libx264, libx265, libvpx-vp9, AAC and libopus encoders. To use another directory, export `FIXTURES_DIR` as an absolute path. Run `python3 tests/integration/run_integration.py > test-results/integration.json` after creating `test-results/` to capture the JSON summary. Diagnostics go to stderr. The integration and benchmark scripts use only Python's standard library.

The native suite uploads ten distinct feeds in one batch, publishes and decodes them simultaneously and checks loops, lifecycle, invalid assets, persistence and cleanup. The browser suite drives the embedded UI with Playwright and plays the live HLS preview in Chrome. Results and logs are under `test-results/`. The Playwright report is at `test-results/playwright-report/index.html`. [Playwright browsers](https://playwright.dev/docs/browsers)

The benchmark runs fresh 1, 5, 10 and 20 stream cases with H.264/AAC copy and VP9/Opus compatibility conversion. It writes `test-results/benchmark.json` and `test-results/benchmark.md`. Startup sampling includes cold conversion. Steady sampling begins after every viewer has decoded a frame and measures the already converted publication separately. CPU and RSS describe the backend and its MediaMTX and FFmpeg workers. Network rates use MediaMTX path counters. Each viewer measures time to its first decoded frame. The fixtures are 640×360 at 25 fps, so use the results as a controlled local comparison. For a shorter run, use `make benchmark BENCH_ARGS='--counts 1 5 --seconds 8'`.

`make clean` removes Cargo output, compiled frontend assets, generated fixtures, test results and release archives. The app data directory remains intact.

See the [configuration and storage contract](docs/ARCHITECTURE.md) and [OpenAPI schema](docs/openapi.yaml) for API development.
