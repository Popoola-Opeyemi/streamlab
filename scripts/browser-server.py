"""Start an isolated production backend for Playwright's webServer fixture."""

import argparse
from pathlib import Path
import signal
import sys
import tempfile
import threading

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))
from harness import FIXTURES, ROOT, Server, preflight


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", required=True, type=int)
    args = parser.parse_args()
    preflight()
    if not (FIXTURES / "corrupted.mp4").is_file():
        raise SystemExit("Run make fixtures first.")
    reports = ROOT / "test-results"
    reports.mkdir(exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="browser-", dir=reports))
    server = Server(directory / "data", STREAMLAB_HTTP_PORT=str(args.port))
    stopping = threading.Event()
    signal.signal(signal.SIGINT, lambda *_: stopping.set())
    signal.signal(signal.SIGTERM, lambda *_: stopping.set())
    try:
        server.start()
        print(f"Playwright backend log: {server.log}", flush=True)
        while not stopping.wait(0.25):
            if server.proc.poll() is not None:
                raise RuntimeError(f"Backend exited during Playwright run\n{server.log_tail()}")
    finally:
        server.close()


if __name__ == "__main__":
    main()
