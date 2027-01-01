"""Shared native test helpers. Requires Python 3.10+ on macOS or Linux."""

import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import sys
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = Path(os.environ.get("FIXTURES_DIR", ROOT / "tests/fixtures")).resolve()
SERVER = Path(os.environ.get("STREAMLAB_TEST_BIN", ROOT / "target/release/streamlab-server")).resolve()
HTTP_TIMEOUT = 20
FRAME_BYTES = 32 * 18 * 3


def tool(name):
    return os.environ.get("STREAMLAB_" + name.upper(), name)


def eventually(check, *, timeout=30, label="condition"):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.2)
    raise AssertionError(f"timed out waiting for {label}")


def request(base, path, *, method="GET", data=None, headers=None, expect=200):
    headers = dict(headers or {})
    if isinstance(data, dict):
        data = json.dumps(data).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(base + path, data=data, method=method, headers=headers)
    try:
        response = urllib.request.urlopen(req, timeout=HTTP_TIMEOUT)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        payload = response.read()
        assert response.status == expect, (
            f"{method} {path}: wanted {expect}, got {response.status}: {payload[:500]!r}"
        )
        if response.headers.get_content_type() == "application/json":
            return json.loads(payload)
        return payload


def reserve_ports(count):
    with contextlib.ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket()) for _ in range(count)]
        for sock in sockets:
            sock.bind(("127.0.0.1", 0))
        return [sock.getsockname()[1] for sock in sockets]


def processes():
    # Snapshot both platforms using the same ps fields. Ignore zombie rows for
    # CPU and RSS, but keep them in cleanup checks so leaked zombies fail too.
    output = subprocess.check_output(
        ["ps", "-axww", "-o", "pid=,ppid=,pgid=,pcpu=,rss=,stat=,command="], text=True,
        env=dict(os.environ, LC_ALL="C"), errors="replace",
    )
    rows = {}
    for line in output.splitlines():
        fields = line.split(None, 6)
        if len(fields) < 7:
            continue
        pid, parent, group, cpu, rss, state, command = fields
        rows[int(pid)] = {
            "ppid": int(parent), "pgid": int(group), "cpu": float(cpu),
            "rss_kib": int(rss), "state": state, "command": command,
            "name": Path(command.split()[0]).name,
        }
    return rows


class Server:
    def __init__(self, data, **overrides):
        self.data = data
        self.data.mkdir(parents=True, exist_ok=True)
        self.import_dir = data / "import"
        self.import_dir.mkdir(exist_ok=True)
        http, self.rtsp, self.control, hls = reserve_ports(4)
        self.control_base = f"http://127.0.0.1:{self.control}"
        self.env = {
            **os.environ, "STREAMLAB_HTTP_HOST": "127.0.0.1", "STREAMLAB_RTSP_HOST": "127.0.0.1",
            "STREAMLAB_HTTP_PORT": str(http), "STREAMLAB_RTSP_PORT": str(self.rtsp),
            "STREAMLAB_CONTROL_PORT": str(self.control), "STREAMLAB_HLS_PORT": str(hls),
            "STREAMLAB_DATA_DIR": str(data), "STREAMLAB_IMPORT_DIR": str(self.import_dir),
            "STREAMLAB_CONVERSION_JOBS": "1", "RUST_LOG": os.environ.get("RUST_LOG", "info"),
            **overrides,
        }
        self.base = "http://127.0.0.1:" + self.env["STREAMLAB_HTTP_PORT"]
        self.log = data.parent / f"server-{http}.log"
        self.proc = None
        self.last_cleanup = None

    def start(self, *, healthy=True):
        with self.log.open("ab") as log:
            self.proc = subprocess.Popen(
                [str(SERVER)], cwd=ROOT, env=self.env, stdout=log, stderr=log,
                start_new_session=True,
            )

        def ready():
            if self.proc.poll() is not None:
                raise AssertionError(f"server exited {self.proc.returncode}\n{self.log_tail()}")
            try:
                health = self.api("/api/health")
            except (OSError, urllib.error.URLError):
                return False
            return health if healthy is None or health["rtsp_healthy"] == healthy else False

        return eventually(ready, label=f"server health ({self.base})")

    def log_tail(self):
        return self.log.read_text(errors="replace")[-6000:]

    def group(self):
        if not self.proc:
            return {}
        rows = processes()
        ids = {self.proc.pid}
        while True:
            children = {pid for pid, row in rows.items()
                        if row["pgid"] == self.proc.pid or row["ppid"] in ids}
            if children <= ids:
                return {pid: rows[pid] for pid in ids if pid in rows}
            ids.update(children)

    def child_pids(self, name):
        return {pid for pid, row in self.group().items() if row["name"] == name}

    def close(self):
        if not self.proc:
            return
        started = time.monotonic()
        descendants = set(self.group()) - {self.proc.pid}
        try:
            if self.proc.poll() is None:
                self.proc.send_signal(signal.SIGINT)
                self.proc.wait(timeout=15)

            def reaped():
                # Check known descendants as well as the original process group.
                return not any(
                    pid in descendants or row["pgid"] == self.proc.pid
                    for pid, row in processes().items()
                )

            eventually(reaped, timeout=5, label=f"server process tree cleanup ({self.proc.pid})")
            assert self.proc.returncode == 0, f"unexpected shutdown {self.proc.returncode}"
            self.last_cleanup = {"ok": True, "seconds": time.monotonic() - started}
        except (AssertionError, subprocess.TimeoutExpired):
            self.last_cleanup = {"ok": False, "seconds": time.monotonic() - started}
            self.force_close()
            raise

    def force_close(self):
        if self.proc:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(self.proc.pid, signal.SIGKILL)
            self.proc.wait(timeout=5)

    def api(self, path, **kwargs):
        return request(self.base, path, **kwargs)

    def upload(self, *files, names=None):
        boundary = uuid.uuid4().hex
        body = bytearray()
        for path, name in zip(files, names or [path.name for path in files], strict=True):
            body.extend(
                (f"--{boundary}\r\nContent-Disposition: form-data; name=\"files\";"
                 f" filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").encode()
            )
            body.extend(path.read_bytes())
            body.extend(b"\r\n")
        body.extend(f"--{boundary}--\r\n".encode())
        return self.api("/api/videos", method="POST", data=bytes(body), expect=201,
                        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})

    def stream(self, video):
        return self.api(f"/api/streams/{video['id']}")

    def mutate(self, video, action):
        return self.api(f"/api/streams/{video['id']}/{action}", method="POST")

    def patch(self, video, **fields):
        return self.api(f"/api/videos/{video['id']}", method="PATCH", data=fields)

    def delete(self, video):
        return self.api(f"/api/videos/{video['id']}", method="DELETE", expect=204)

    def wait_state(self, video, state, **kwargs):
        def matches():
            stream = self.stream(video)
            return stream if stream["state"] == state else None

        return eventually(
            matches, label=f"{video['stream']['path']} {state}", **kwargs,
        )


@contextlib.contextmanager
def running_server(data, **kwargs):
    server = Server(data, **kwargs)
    try:
        server.start()
        yield server
    except BaseException:
        if server.log.exists():
            print(server.log_tail(), file=sys.stderr, flush=True)
        raise
    finally:
        server.close()


class Decoder:
    """Drain frame-sized RGB images as FFmpeg decodes RTSP over TCP."""

    def __init__(self, url, *, limit=None, track_hashes=False):
        self.started = time.monotonic()
        self.first_seconds = None
        self.frames = 0
        self.hashes = [] if track_hashes else None
        self.stderr = tempfile.TemporaryFile()
        command = [
            tool("ffmpeg"), "-nostdin", "-hide_banner", "-loglevel", "error", "-xerror",
            "-rtsp_transport", "tcp", "-timeout", "15000000", "-analyzeduration", "1000000",
            "-threads", "1", "-filter_threads", "1", "-i", url,
            "-map", "0:v:0", "-an", "-vf", "scale=32:18,format=rgb24", "-fps_mode", "passthrough",
            "-c:v", "rawvideo", "-threads:v", "1",
        ]
        if limit is not None:
            command.extend(["-frames:v", str(limit)])
        command.extend(["-f", "rawvideo", "pipe:1"])
        try:
            self.proc = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=self.stderr)
        except BaseException:
            self.stderr.close()
            raise
        self.thread = threading.Thread(target=self.drain, daemon=True)
        self.thread.start()

    def drain(self):
        for frame in iter(lambda: self.proc.stdout.read(FRAME_BYTES), b""):
            if len(frame) != FRAME_BYTES:
                break
            if self.first_seconds is None:
                self.first_seconds = time.monotonic() - self.started
            if self.hashes is not None:
                self.hashes.append(hashlib.sha256(frame).hexdigest())
            self.frames += 1

    def diagnostics(self):
        self.stderr.seek(0)
        return self.stderr.read().decode(errors="replace")[-3000:]

    def wait(self, minimum, timeout=25):
        def decoded():
            if self.frames >= minimum:
                return True
            if self.proc.poll() is not None:
                self.thread.join(timeout=2)
                if self.frames < minimum:
                    raise AssertionError(
                        f"decoder exited {self.proc.returncode} after {self.frames} frames: "
                        f"{self.diagnostics()}"
                    )
                return True
            return False

        eventually(decoded, timeout=timeout, label=f"{minimum} decoded frames")

    def finish(self, minimum, timeout=25):
        self.wait(minimum, timeout)
        assert self.proc.wait(timeout=5) == 0, self.diagnostics()
        self.thread.join(timeout=5)
        assert self.frames >= minimum

    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=3)
        self.thread.join(timeout=3)
        self.proc.stdout.close()
        self.stderr.close()


def preflight():
    if not SERVER.is_file():
        raise SystemExit(f"Build the server first or set STREAMLAB_TEST_BIN ({SERVER})")
    for name in ("ffmpeg", "ffprobe", "mediamtx"):
        if not shutil.which(tool(name)):
            raise SystemExit(f"Missing {name}; set STREAMLAB_{name.upper()} or update PATH")
    if not (FIXTURES / "cam-10.mp4").is_file():
        raise SystemExit("Fixtures are missing. Run make fixtures first.")
