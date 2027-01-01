"""Measure isolated local StreamLab cases with one real decoder per stream."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))
from harness import Decoder, FIXTURES, ROOT, Server, eventually, preflight, request, tool


class ProcessSampler:
    def __init__(self, server, interval):
        self.server = server
        self.interval = interval
        self.phase = "startup"
        self.samples = []
        self.errors = []
        self.stop_event = threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def run(self):
        start = time.monotonic()
        mediamtx = Path(tool("mediamtx")).name
        ffmpeg = Path(tool("ffmpeg")).name
        while not self.stop_event.is_set():
            try:
                phase = self.phase
                group = {
                    name: {"cpu_percent": 0.0, "rss_kib": 0, "processes": 0}
                    for name in ("backend", "mediamtx", "ffmpeg")
                }
                for pid, row in self.server.group().items():
                    if row["state"].startswith("Z"):
                        continue
                    name = {mediamtx: "mediamtx", ffmpeg: "ffmpeg"}.get(row["name"])
                    if pid == self.server.proc.pid:
                        name = "backend"
                    if name:
                        group[name]["cpu_percent"] += row["cpu"]
                        group[name]["rss_kib"] += row["rss_kib"]
                        group[name]["processes"] += 1
                self.samples.append({"seconds": time.monotonic() - start, "phase": phase, **group})
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                self.errors.append(str(error))
            self.stop_event.wait(self.interval)

    def close(self):
        self.stop_event.set()
        self.thread.join(timeout=5)


def summarize_samples(samples):
    result = {}
    for phase in ("startup", "steady"):
        rows = [sample for sample in samples if sample["phase"] == phase]
        result[phase] = {"sample_count": len(rows)}
        if rows:
            for name in ("backend", "mediamtx", "ffmpeg", "total"):
                readings = [([sample[name]] if name != "total" else
                             [sample[group] for group in ("backend", "mediamtx", "ffmpeg")])
                            for sample in rows]
                cpus = [sum(reading["cpu_percent"] for reading in groups) for groups in readings]
                rss = [sum(reading["rss_kib"] for reading in groups) for groups in readings]
                result[phase][name] = {
                    "mean_cpu_percent": statistics.fmean(cpus),
                    "peak_cpu_percent": max(cpus),
                    "mean_rss_kib": statistics.fmean(rss),
                    "peak_rss_kib": max(rss),
                }
    return result


def path_counters(server, wanted):
    rows = request(server.control_base, "/v3/paths/list?itemsPerPage=100")["items"]
    by_path = {}
    for row in rows:
        if row["name"] in wanted:
            inbound = row.get("inboundBytes", row.get("bytesReceived"))
            outbound = row.get("outboundBytes", row.get("bytesSent"))
            assert isinstance(inbound, int) and isinstance(outbound, int), row
            by_path[row["name"]] = (inbound, outbound)
    assert set(by_path) == wanted, f"missing control paths: {wanted - set(by_path)}"
    return by_path


def latencies(values):
    if not values:
        return None
    ordered = sorted(values)
    return {
        "min": ordered[0], "median": statistics.median(ordered),
        "p95": ordered[math.ceil(0.95 * len(ordered)) - 1], "max": ordered[-1],
    }


def run_case(root, count, mode, args):
    directory = root / f"{mode}-{count:02d}"
    server = Server(directory / "data", STREAMLAB_HLS_PORT="0")
    result = {
        "streams": count, "mode": mode, "errors": [], "decoders": [], "restarts": {},
        "decode_errors": {},
        "log": str(server.log),
    }
    sampler = None
    ffmpeg = Path(tool("ffmpeg")).name
    try:
        server.start()
        source = FIXTURES / ("cam-01.mp4" if mode == "copy" else "vp9-sample.webm")
        for_upload = [f"bench-{idx:02d}{source.suffix}" for idx in range(1, count + 1)]
        upload = server.upload(*([source] * count), names=for_upload)
        assert not upload["errors"] and len(upload["videos"]) == count, upload["errors"]
        videos = upload["videos"]
        for video in videos:
            server.patch(video, compatibility_conversion=(mode == "conversion"),
                         convert_audio=(mode == "conversion"))

        sampler = ProcessSampler(server, args.sample_seconds)
        start_requested = time.monotonic()
        started = server.api("/api/streams/start-all", method="POST")
        assert not started["errors"], started["errors"]
        paths = {video["stream"]["path"] for video in videos}
        with ExitStack() as readers, ThreadPoolExecutor(max_workers=count) as pool:
            def connect(video):
                def ready():
                    stream = server.stream(video)
                    if stream["state"] == "error":
                        raise AssertionError(f"{stream['path']}: {stream['error']}")
                    return stream if stream["state"] == "streaming" else None

                stream = eventually(ready, timeout=args.startup_timeout,
                                    label=f"{video['stream']['path']} streaming")
                ready_seconds = time.monotonic() - start_requested
                assert stream["video_copy"] is (mode == "copy"), stream
                return Decoder(stream["local_rtsp_url"]), ready_seconds, stream["video_copy"]

            futures = [(video, pool.submit(connect, video)) for video in videos]
            active = {}
            publication = {}
            for video, future in futures:
                path = video["stream"]["path"]
                try:
                    decoder, ready_seconds, video_copy = future.result()
                    readers.callback(decoder.close)
                    active[path] = decoder
                    publication[path] = {"ready_seconds": ready_seconds, "video_copy": video_copy}
                except (AssertionError, OSError) as error:
                    result["errors"].append(f"{path}: {error}")

            waits = [(path, pool.submit(decoder.wait, 1, args.startup_timeout))
                     for path, decoder in active.items()]
            for path, future in waits:
                try:
                    future.result()
                except (AssertionError, OSError) as error:
                    result["decode_errors"][path] = str(error)

            if mode == "conversion" and len(active) == count:
                cache_files = [
                    file for file in (server.data / "cache").rglob("*.mp4")
                    if not file.name.startswith(".") and file.stat().st_size > 0
                ]
                result["conversion_cache_files"] = len(cache_files)
                if len(cache_files) != count:
                    result["errors"].append(f"Expected {count} converted files, got {len(cache_files)}")
            if len(active) == count and all(reader.first_seconds is not None for reader in active.values()):
                sampler.phase = "steady"
                initial = path_counters(server, paths)
                measure_start = time.monotonic()
                initial_frames = {path: decoder.frames for path, decoder in active.items()}
                deadline = measure_start + args.seconds
                while time.monotonic() < deadline:
                    for stream in server.api("/api/streams"):
                        if stream["error"] and stream["error"] not in result["errors"]:
                            result["errors"].append(stream["error"])
                        result["restarts"][stream["path"]] = stream["restarts"]
                    time.sleep(min(args.sample_seconds, max(0, deadline - time.monotonic())))
                final = path_counters(server, paths)
                elapsed = time.monotonic() - measure_start
                differences = {
                    path: [b - a for a, b in zip(initial[path], final[path], strict=True)]
                    for path in paths
                }
                network = [0, 0]
                for path, (inbound, outbound) in differences.items():
                    if inbound <= 0 or outbound <= 0:
                        result["errors"].append(f"{path}: missing network progress or counters reset")
                    network[0] += inbound
                    network[1] += outbound
                result["network"] = {
                    "seconds": elapsed, "inbound_bytes": network[0], "outbound_bytes": network[1],
                    "inbound_bits_per_second": network[0] * 8 / elapsed,
                    "outbound_bits_per_second": network[1] * 8 / elapsed,
                }
                for path, decoder in active.items():
                    if decoder.frames == initial_frames[path]:
                        result["decode_errors"][path] = "no decoded frames during sampling"

            for path, decoder in active.items():
                first = decoder.first_seconds
                if decoder.proc.poll() is not None:
                    result["decode_errors"][path] = f"decoder exited: {decoder.diagnostics()}"
                result["decoders"].append({
                    "path": path, "frames": decoder.frames, **publication[path],
                    "attach_to_first_frame_seconds": first,
                    "start_to_first_frame_seconds": (decoder.started + first - start_requested
                                                     if first is not None else None),
                })
            result["publication_ready_seconds"] = latencies([row["ready_seconds"]
                                                              for row in result["decoders"]])
            result["start_to_first_frame_seconds"] = latencies([
                row["start_to_first_frame_seconds"] for row in result["decoders"]
                if row["start_to_first_frame_seconds"] is not None
            ])
            result["attach_to_first_frame_seconds"] = latencies([
                row["attach_to_first_frame_seconds"] for row in result["decoders"]
                if row["attach_to_first_frame_seconds"] is not None
            ])

        sampler.close()
        stop_requested = time.monotonic()
        stopped = server.api("/api/streams/stop-all", method="POST")
        assert not stopped["errors"], stopped["errors"]
        eventually(lambda: not server.child_pids(ffmpeg), label="publication process cleanup")
        assert all(s["state"] == "stopped" and s["readers"] == 0 for s in server.api("/api/streams"))
        result["stop_cleanup_seconds"] = time.monotonic() - stop_requested
    except Exception as error:
        result["errors"].append(f"{type(error).__name__}: {error}")
    finally:
        result["errors"].extend(f"{path}: {reason}" for path, reason in result["decode_errors"].items())
        if sampler:
            sampler.close()
            result["process_samples"] = sampler.samples
            result["processes"] = summarize_samples(sampler.samples)
            result["errors"].extend(sampler.errors)
            steady = [s for s in sampler.samples if s["phase"] == "steady"]
            expected = {"backend": 1, "mediamtx": 1, "ffmpeg": count}
            if not any(all(row[name]["processes"] == n for name, n in expected.items())
                       for row in steady):
                result["errors"].append("No complete steady-state process sample")
        try:
            server.close()
        except (AssertionError, OSError, subprocess.SubprocessError) as error:
            result["errors"].append(f"shutdown: {error}")
        result["shutdown_cleanup"] = server.last_cleanup
        result["restart_total"] = sum(result["restarts"].values())
    return result


def write_report(output, report):
    output.write_text(json.dumps(report, indent=2) + "\n")

    def number(value):
        return "—" if value is None else f"{value:.2f}"

    lines = [
        "# StreamLab local benchmark", "",
        f"Measured on {report['system']} ({report['logical_cpus']} logical CPUs).",
        f"Collected steady measurements for {report['steady_seconds']} seconds per case.", "",
        "| Mode | Streams | Decoded | Ready p95 s | First frame p95 s | Attach p95 s | "
        "Steady mean CPU % | Steady peak RSS MiB | In Mbps | Out Mbps | Errors | Restarts | "
        "Decode failures | Stop s | Shutdown clean |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |",
    ]
    for case in report["cases"]:
        steady = case.get("processes", {}).get("steady", {}).get("total", {})
        network = case.get("network", {})
        values = [
            case["mode"], case["streams"],
            sum(row["attach_to_first_frame_seconds"] is not None for row in case["decoders"]),
            number((case.get("publication_ready_seconds") or {}).get("p95")),
            number((case.get("start_to_first_frame_seconds") or {}).get("p95")),
            number((case.get("attach_to_first_frame_seconds") or {}).get("p95")),
            number(steady.get("mean_cpu_percent")),
            number(steady["peak_rss_kib"] / 1024 if steady else None),
            number(network["inbound_bits_per_second"] / 1e6 if network else None),
            number(network["outbound_bits_per_second"] / 1e6 if network else None),
            len(case["errors"]), case["restart_total"],
            len(case["decode_errors"]), number(case.get("stop_cleanup_seconds")),
            "yes" if (case["shutdown_cleanup"] or {}).get("ok") else "no",
        ]
        lines.append("| " + " | ".join(map(str, values)) + " |")
    lines.extend([
        "", "Ready and first frame are timed from the start-all request. Attach measures "
        "from launching each viewer. CPU sums per-process ps readings. RSS sums resident "
        "sizes and can count shared pages in more than one process. Viewer CPU and RSS "
        "are excluded. Network rates come from MediaMTX path counter deltas.", "",
        "The JSON report includes startup and steady measurements for each process group, "
        "per-path decode and restart results, shutdown timings, errors, and backend log paths.",
    ])
    output.with_suffix(".md").write_text("\n".join(lines) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--counts", type=int, nargs="+", default=[1, 5, 10, 20])
    parser.add_argument("--modes", choices=["copy", "conversion"], nargs="+",
                        default=["copy", "conversion"])
    parser.add_argument("--seconds", type=float, default=20)
    parser.add_argument("--sample-seconds", type=float, default=1)
    parser.add_argument("--startup-timeout", type=float, default=120)
    parser.add_argument("--output", type=Path, default=ROOT / "test-results/benchmark.json")
    args = parser.parse_args()
    if args.output.suffix != ".json":
        parser.error("--output must end in .json")
    if min(args.counts) < 1 or max(args.counts) > 99:
        parser.error("counts must be between 1 and 99")
    if args.seconds <= 0 or args.sample_seconds <= 0 or args.startup_timeout <= 0:
        parser.error("times must be positive")
    preflight()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="benchmark-", dir=args.output.parent.resolve()))
    report = {
        "system": platform.platform(), "logical_cpus": os.cpu_count(),
        "steady_seconds": args.seconds, "sample_seconds": args.sample_seconds,
        "fixture": {"width": 640, "height": 360, "fps": 25, "duration_seconds": 4,
                    "copy": "H.264/AAC", "conversion": "VP9/Opus to H.264/AAC"},
        "cases": [],
    }
    for count in args.counts:
        for mode in args.modes:
            print(f"Measuring {count} {mode} stream(s)", flush=True)
            case = run_case(root, count, mode, args)
            report["cases"].append(case)
            write_report(args.output, report)
            decoded = sum(row["frames"] > 0 for row in case["decoders"])
            print(f"  decoded {decoded}/{count}, "
                  f"{len(case['errors'])} errors, {case['restart_total']} restarts", flush=True)
    print(f"Reports written to {args.output} and {args.output.with_suffix('.md')}")
    return any(case["errors"] or case["restart_total"] for case in report["cases"])


if __name__ == "__main__":
    raise SystemExit(main())
