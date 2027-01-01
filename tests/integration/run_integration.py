"""Exercise StreamLab end to end through HTTP, decoded RTSP and native processes."""

import concurrent.futures
import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from urllib.parse import urlparse
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from harness import (
    Decoder, FIXTURES, FRAME_BYTES, ROOT, Server, eventually, preflight, processes,
    running_server, tool,
)


class StreamLabIntegration(unittest.TestCase):
    def setUp(self):
        reports = ROOT / "test-results"
        reports.mkdir(exist_ok=True)
        # Retain logs and temporary backend data for diagnosing failed runs.
        self.work = Path(tempfile.mkdtemp(prefix="rtsp-", dir=reports))

    def decode(self, stream, *, frames=12, hashes=False):
        reader = Decoder(stream["local_rtsp_url"], limit=frames, track_hashes=hashes)
        self.addCleanup(reader.close)
        reader.finish(frames)
        return reader

    def test_batch_upload_and_ten_concurrent_decoders(self):
        with running_server(self.work / "data") as server:
            self.assertEqual(server.api("/api/health")["status"], "ok")
            settings = server.api("/api/settings")
            self.assertEqual(settings["rtsp_port"], server.rtsp)
            self.assertIsInstance(settings["interfaces"], list)
            for interface in settings["interfaces"]:
                self.assertTrue(interface["name"] and interface["address"])
            sources = [FIXTURES / f"cam-{i:02}.mp4" for i in range(1, 11)]
            result = server.upload(*sources)
            self.assertEqual(result["errors"], [])
            videos = sorted(result["videos"], key=lambda v: v["filename"])
            self.assertEqual(len(videos), 10)
            self.assertEqual({video["id"] for video in videos}, set(range(1, 11)))
            self.assertEqual({video["filename"] for video in videos}, {path.name for path in sources})
            urls = {video["stream"]["rtsp_url"] for video in videos}
            self.assertEqual(len(urls), 10)
            for video in videos:
                stream = video["stream"]
                url = urlparse(stream["rtsp_url"])
                self.assertEqual(stream["path"], f"camera-{video['id']:02}")
                self.assertEqual((url.scheme, url.hostname, url.port, url.path),
                                 ("rtsp", "127.0.0.1", server.rtsp, "/" + stream["path"]))
                info = video["metadata"]
                self.assertEqual((info["width"], info["height"], info["video_codec"],
                                  info["audio_codec"]), (640, 360, "h264", "aac"))
                self.assertAlmostEqual(info["fps"], 25, delta=0.1)
                self.assertAlmostEqual(info["duration_seconds"], 4, delta=0.15)

            started = server.api("/api/streams/start-all", method="POST")
            self.assertEqual(started["errors"], [])
            self.assertEqual({s["id"] for s in started["streams"]}, set(range(1, 11)))
            streams = [server.wait_state(video, "streaming") for video in videos]
            self.assertTrue(all(s["video_copy"] is True for s in streams))

            with contextlib.ExitStack() as readers:
                decoders = []
                for stream in streams:
                    reader = Decoder(stream["rtsp_url"], track_hashes=True)
                    readers.callback(reader.close)
                    decoders.append(reader)

                def all_attached():
                    rows = server.api("/api/streams")
                    return len(rows) == 10 and all(s["readers"] >= 1 for s in rows)

                eventually(all_attached, label="all ten readers attached simultaneously")
                with concurrent.futures.ThreadPoolExecutor(max_workers=10) as pool:
                    list(pool.map(lambda reader: reader.wait(205), decoders))

                # Compare decoded images with the source assigned to each URL.
                # Timestamp offsets and mid-GOP joins do not change frame content.
                for source, reader in zip(sources, decoders, strict=True):
                    reference = subprocess.check_output([
                        tool("ffmpeg"), "-nostdin", "-v", "error", "-threads", "1",
                        "-filter_threads", "1", "-i", str(source), "-an", "-vf",
                        "scale=32:18,format=rgb24", "-c:v", "rawvideo", "-threads:v", "1",
                        "-f", "rawvideo", "pipe:1",
                    ], timeout=10)
                    expected = [
                        hashlib.sha256(reference[i:i + FRAME_BYTES]).hexdigest()
                        for i in range(0, len(reference), FRAME_BYTES)
                    ]
                    self.assertEqual(len(expected), 100)
                    self.assertGreater(len(set(expected)), 8)
                    received = reader.hashes[:200]
                    self.assertTrue(any(received == (expected * 3)[i:i+200] for i in range(100)),
                                    f"{source.name}: decoded frames did not loop in order")

                # Keep all ten readers attached while probing and opening more clients.
                with concurrent.futures.ThreadPoolExecutor(max_workers=10) as pool:
                    list(pool.map(self.probe, streams))
                    list(pool.map(self.null_decode, streams))
                    if self.gst_available():
                        list(pool.map(self.gst_decode, streams))

                with contextlib.closing(Decoder(streams[0]["local_rtsp_url"])) as second:
                    second.wait(25)
                    eventually(lambda: server.stream(videos[0])["readers"] >= 2,
                               label="two readers on one path")
                server.mutate(videos[0], "stop")
                server.wait_state(videos[0], "stopped")
                self.assert_rtsp_unavailable(streams[0])
                targets = [(r, r.frames + 5) for r in decoders[1:]]
                for reader, target in targets:
                    reader.wait(target)
                self.assertTrue(all(server.stream(v)["state"] == "streaming" for v in videos[1:]))

            before = self.catalog(server)
            server.close()
            server.start()
            self.assertEqual(before, self.catalog(server))
            self.assertTrue(all(s["state"] == "stopped" for s in server.api("/api/streams")))
            self.assertEqual(server.api("/api/streams/start-all", method="POST")["errors"], [])
            for video in videos:
                server.wait_state(video, "streaming")
            stopped = server.api("/api/streams/stop-all", method="POST")
            self.assertEqual(stopped["errors"], [])
            for video in videos:
                server.wait_state(video, "stopped")
                server.delete(video)
            self.assertEqual(server.api("/api/videos"), [])
            eventually(lambda: not server.child_pids(Path(tool("ffmpeg")).name),
                       label="all publishers reaped")
            self.assertFalse(any(p.is_file() for p in (server.data / "videos").rglob("*")))

    def test_assets_import_and_persistence(self):
        data = self.work / "data"
        with running_server(data) as server:
            result = server.upload(*(FIXTURES / file for file in (
                "video-only.mp4", "corrupted.mp4", "not-a-video.txt", "audio-only.mp4",
            )))
            self.assertEqual(len(result["videos"]), 1)
            self.assertEqual({e["filename"] for e in result["errors"]},
                             {"corrupted.mp4", "not-a-video.txt", "audio-only.mp4"})
            self.assertTrue(all(e["code"] and e["message"] for e in result["errors"]))
            # Verify all-invalid requests have stable, structured item errors.
            failed = server.upload(FIXTURES / "corrupted.mp4")
            self.assertEqual(failed["videos"], [])
            self.assertEqual(failed["errors"][0]["code"],
                             next(e["code"] for e in result["errors"] if e["filename"] == "corrupted.mp4"))

            video = result["videos"][0]
            self.assertIsNone(video["metadata"]["audio_codec"])
            if video["thumbnail_url"]:
                self.assertTrue(server.api(video["thumbnail_url"]).startswith(b"\xff\xd8"))
            server.mutate(video, "start")
            self.probe(server.wait_state(video, "streaming"), audio=False)
            self.decode(server.wait_state(video, "streaming"))
            server.mutate(video, "stop")

            shutil.copyfile(FIXTURES / "cam-01.mp4", server.import_dir / "imported.mp4")
            imported = server.api("/api/videos/import", method="POST", data={"filenames": ["imported.mp4"]},
                                  expect=201)
            self.assertEqual(imported["errors"], [])
            self.assertEqual(len(imported["videos"]), 1)
            imported = imported["videos"][0]
            self.assertEqual(imported["metadata"]["audio_codec"], "aac")
            server.mutate(imported, "start")
            stream = server.wait_state(imported, "streaming")
            audio = subprocess.check_output([
                tool("ffmpeg"), "-nostdin", "-v", "error", "-rtsp_transport", "tcp",
                "-timeout", "10000000", "-i", stream["local_rtsp_url"], "-map", "0:a:0",
                "-vn", "-frames:a", "12", "-c:a", "pcm_s16le", "-f", "s16le", "pipe:1",
            ], timeout=20)
            self.assertGreater(len(audio), 8192)
            self.assertTrue(any(audio))

            original_path = video["stream"]["path"]
            # Choose an actual local address when available. Loopback remains
            # valid on a test machine without any other network interface.
            settings = server.api("/api/settings")
            host = next((item["address"] for item in settings["interfaces"]
                         if not item["address"].startswith("127.") and ":" not in item["address"]),
                        "127.0.0.1")
            settings = server.api("/api/settings", method="PATCH", data={"advertised_host": host})
            self.assertEqual(settings["advertised_host"], host)
            video = server.patch(video, camera_name="Parking Bay", filename="parking.mp4",
                                 mode="on_demand", compatibility_conversion=True, convert_audio=True)
            self.assertEqual(video["stream"]["path"], original_path)
            self.assertEqual(urlparse(video["stream"]["rtsp_url"]).hostname, host)

            # Restart the same server configuration and ports against the same data.
            server.close()
            server.start()
            restored = server.api(f"/api/videos/{video['id']}")
            self.assertEqual(restored["camera_name"], "Parking Bay")
            self.assertEqual(restored["filename"], "parking.mp4")
            self.assertEqual(restored["metadata"], video["metadata"])
            self.assertEqual(restored["stream"]["path"], original_path)
            self.assertEqual(restored["stream"]["rtsp_url"], video["stream"]["rtsp_url"])
            self.assertEqual(restored["stream"]["mode"], "on_demand")
            self.assertTrue(restored["stream"]["compatibility_conversion"])
            self.assertTrue(restored["stream"]["convert_audio"])
            self.assertEqual(server.stream(imported)["state"], "stopped")
            self.assertEqual(restored["stream"]["state"], "stopped")
            self.assertEqual(server.api("/api/settings")["advertised_host"], host)
            server.delete(restored)
            fresh = server.upload(FIXTURES / "video-only.mp4")["videos"][0]
            self.assertGreater(fresh["id"], max(restored["id"], imported["id"]))

    def test_idempotence_restart_and_subprocess_recovery(self):
        ffmpeg = Path(tool("ffmpeg")).name
        with running_server(self.work / "data") as server:
            video = server.upload(FIXTURES / "video-only.mp4")["videos"][0]
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                list(pool.map(lambda _: server.mutate(video, "start"), range(8)))
            stream = server.wait_state(video, "streaming")
            previous = server.child_pids(ffmpeg)
            self.assertEqual(len(previous), 1)
            self.decode(stream)
            server.mutate(video, "restart")
            self.decode(server.wait_state(video, "streaming"))
            new = server.child_pids(ffmpeg)
            self.assertEqual(len(new), 1)
            self.assertTrue(previous.isdisjoint(processes()))
            # Kill the publisher while active to exercise the retry and reaping path.
            os.kill(next(iter(new)), signal.SIGKILL)
            eventually(lambda: server.stream(video)["restarts"] > 0, timeout=50,
                       label="publisher retry counter")
            self.decode(server.wait_state(video, "streaming", timeout=50))
            self.assertTrue(new.isdisjoint(processes()))

            # Conflicting requests on one camera may finish in any order.
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                list(pool.map(lambda action: server.mutate(video, action),
                              ["start", "stop", "restart", "stop"] * 2))
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                list(pool.map(lambda _: server.mutate(video, "stop"), range(8)))
            server.wait_state(video, "stopped")
            eventually(lambda: not server.child_pids(ffmpeg), label="publisher reaped after stop")
            self.assert_rtsp_unavailable(stream)

            server.mutate(video, "start")
            self.decode(server.wait_state(video, "streaming"))
            server.delete(video)
            missing = server.api(f"/api/streams/{video['id']}", expect=404)
            self.assertTrue(missing["error"]["code"] and missing["error"]["message"])
            eventually(lambda: not server.child_pids(ffmpeg), label="publisher reaped after delete")
            self.assert_rtsp_unavailable(stream)

    def assert_rtsp_unavailable(self, stream):
        probe = subprocess.run([
            tool("ffmpeg"), "-nostdin", "-v", "error", "-rtsp_transport", "tcp",
            "-timeout", "3000000", "-i", stream["local_rtsp_url"], "-frames:v", "1",
            "-f", "null", "-",
        ], capture_output=True, timeout=6)
        self.assertNotEqual(probe.returncode, 0, "stopped RTSP URL still decoded video")
        self.assertTrue(probe.stderr)

    def test_on_demand_sse_and_reconnect(self):
        with running_server(self.work / "data") as server:
            video = server.upload(FIXTURES / "video-only.mp4")["videos"][0]
            server.patch(video, mode="on_demand")
            server.mutate(video, "start")
            stream = server.wait_state(video, "waiting_for_clients")
            ffmpeg = Path(tool("ffmpeg")).name
            self.assertEqual(stream["readers"], 0)
            self.assertFalse(server.child_pids(ffmpeg))
            self.assertEqual(self.status_snapshot(server)[0]["state"], "waiting_for_clients")

            for _ in range(2):
                with contextlib.closing(Decoder(stream["local_rtsp_url"])) as reader:
                    reader.wait(12, timeout=35)
                    eventually(lambda: server.stream(video)["readers"] >= 1, label="on-demand reader")
                    self.assertEqual(self.status_snapshot(server)[0]["state"], "streaming")
                server.wait_state(video, "waiting_for_clients", timeout=60)
                eventually(lambda: not server.child_pids(ffmpeg), label="idle publisher reaped")
            server.mutate(video, "stop")
            server.wait_state(video, "stopped")
            self.assert_rtsp_unavailable(stream)

    def status_snapshot(self, server):
        with urllib.request.urlopen(server.base + "/api/events", timeout=5) as response:
            self.assertEqual(response.headers.get_content_type(), "text/event-stream")
            event = {}
            for _ in range(30):
                line = response.readline().decode().strip()
                if not line and event:
                    if event.get("event") == "status":
                        return json.loads(event["data"])
                    event.clear()
                elif ":" in line:
                    key, value = line.split(":", 1)
                    event[key] = value.strip()
        self.fail("SSE connection did not receive the initial status snapshot")

    def test_hevc_copy(self):
        with running_server(self.work / "data") as server:
            result = server.upload(FIXTURES / "hevc-sample.mp4")
            self.assertEqual(result["errors"], [])
            self.assertEqual(len(result["videos"]), 1)
            video = result["videos"][0]
            self.assertEqual(video["metadata"]["video_codec"], "hevc")
            server.mutate(video, "start")
            stream = server.wait_state(video, "streaming")
            self.assertIs(stream["video_copy"], True)
            self.probe(stream, codec="hevc")
            self.decode(stream)

    def test_vp9_conversion_and_cache_reuse(self):
        with running_server(self.work / "data") as server:
            asset = server.upload(FIXTURES / "vp9-sample.webm")["videos"][0]
            self.assertEqual(asset["metadata"]["video_codec"], "vp9")
            server.patch(asset, compatibility_conversion=False)
            server.mutate(asset, "start")
            self.assertTrue(server.wait_state(asset, "error")["error"])
            server.mutate(asset, "stop")
            server.patch(asset, compatibility_conversion=True, convert_audio=True)
            server.mutate(asset, "start")
            stream = server.wait_state(asset, "streaming", timeout=90)
            self.assertIs(stream["video_copy"], False)
            self.probe(stream)
            self.decode(stream)
            converted = [item for item in (server.data / "cache").rglob("*") if item.is_file()]
            self.assertTrue(converted, "conversion produced no cache file")
            modified = {item: item.stat().st_mtime_ns for item in converted}
            server.mutate(asset, "restart")
            self.decode(server.wait_state(asset, "streaming"))
            self.assertEqual(modified, {item: item.stat().st_mtime_ns for item in converted})

    def test_missing_dependencies(self):
        for dependency in ("MEDIAMTX", "FFMPEG", "FFPROBE"):
            with self.subTest(dependency=dependency):
                server = Server(self.work / dependency.lower(), **{
                    "STREAMLAB_" + dependency: str(self.work / ("missing-" + dependency.lower())),
                })
                try:
                    try:
                        health = server.start(healthy=None)
                    except AssertionError:
                        self.assertIsNotNone(server.proc.poll(), server.log_tail())
                        self.assertNotEqual(server.proc.returncode, 0)
                        self.assertIn(dependency.lower(), server.log_tail().lower())
                        eventually(lambda: not server.group(), label="failed startup cleanup")
                    else:
                        if dependency == "MEDIAMTX":
                            self.assertFalse(health["rtsp_healthy"])
                            self.assertEqual(health["status"], "degraded")
                        elif dependency == "FFPROBE":
                            failure = server.upload(FIXTURES / "video-only.mp4")
                            self.assertEqual(failure["videos"], [])
                            self.assertTrue(failure["errors"][0]["message"])
                        else:
                            upload = server.upload(FIXTURES / "video-only.mp4")
                            if upload["videos"]:
                                asset = upload["videos"][0]
                                server.mutate(asset, "start")
                                self.assertTrue(server.wait_state(asset, "error")["error"])
                            else:
                                self.assertTrue(upload["errors"][0]["message"])
                        server.close()
                finally:
                    if server.proc and (server.proc.poll() is None or server.group()):
                        server.force_close()

    @staticmethod
    def catalog(server):
        return {v["id"]: (v["filename"], v["camera_name"], v["metadata"], v["stream"]["path"],
                          v["stream"]["rtsp_url"], v["stream"]["local_rtsp_url"])
                for v in server.api("/api/videos")}

    def probe(self, stream, audio=True, codec="h264"):
        raw = subprocess.check_output([
            tool("ffprobe"), "-v", "error", "-rtsp_transport", "tcp", "-show_entries",
            "stream=codec_type,codec_name", "-of", "json", stream["local_rtsp_url"],
        ], timeout=25)
        expected = {"video": codec}
        if audio:
            expected["audio"] = "aac"
        self.assertEqual({s["codec_type"]: s["codec_name"] for s in json.loads(raw)["streams"]},
                         expected)

    def null_decode(self, stream):
        result = subprocess.run([
            tool("ffmpeg"), "-nostdin", "-v", "error", "-xerror", "-rtsp_transport", "tcp",
            "-threads", "1", "-i", stream["local_rtsp_url"], "-frames:v", "5",
            "-progress", "pipe:1", "-f", "null", "-",
        ], capture_output=True, text=True, timeout=25)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertRegex(result.stdout, r"(?m)^frame=\s*5$")

    @staticmethod
    def gst_available():
        inspect = shutil.which("gst-inspect-1.0")
        plugins = ("rtspsrc", "rtph264depay", "h264parse", "avdec_h264", "fakesink")
        return bool(inspect and shutil.which("gst-launch-1.0") and all(
            subprocess.run([inspect, plugin], capture_output=True, timeout=10).returncode == 0
            for plugin in plugins))

    def gst_decode(self, stream):
        result = subprocess.run([
            "gst-launch-1.0", "-m", "rtspsrc", f"location={stream['local_rtsp_url']}",
            "protocols=tcp", "latency=100", "!", "application/x-rtp,media=video,encoding-name=H264",
            "!", "rtph264depay", "!", "h264parse", "!", "avdec_h264", "!", "fakesink",
            "num-buffers=12", "sync=false",
        ], capture_output=True, text=True, timeout=25, env=dict(os.environ, LC_ALL="C"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("EOS", result.stdout, result.stdout[-3000:])


if __name__ == "__main__":
    try:
        preflight()
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(StreamLabIntegration)
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        report = {"ok": result.wasSuccessful(), "tests": result.testsRun,
                  "gstreamer_available": StreamLabIntegration.gst_available(),
                  "failures": {str(t): msg for t, msg in result.failures + result.errors},
                  "skipped": {str(t): msg for t, msg in result.skipped}}
    except (Exception, SystemExit) as exc:
        report = {"ok": False, "error": str(exc)}
    print(json.dumps(report, indent=2))
    sys.exit(0 if report["ok"] else 1)
