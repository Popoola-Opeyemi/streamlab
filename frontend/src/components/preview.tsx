import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";

export function Preview({ url }: { url: string }) {
  const element = useRef<HTMLVideoElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [message, setMessage] = useState("");
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const video = element.current;
    if (!video) return;
    const player = video;
    let disposed = false;
    let detach = () => {};

    function ready() {
      window.clearTimeout(timeout);
      setLoading(false);
    }

    function fail(reason: string) {
      if (disposed) return;
      ready();
      setMessage(reason);
      detach();
    }

    function resetPlayer() {
      player.pause();
      player.removeAttribute("src");
      player.load();
    }

    const timeout = window.setTimeout(() => fail("The preview did not become ready. Check the camera status and retry."), 35_000);
    player.addEventListener("canplay", ready);
    const mediaError = () => fail("The browser could not play this HLS stream. Check the video codec and camera status.");
    player.addEventListener("error", mediaError);
    setMessage("");
    setLoading(true);

    void import("hls.js").then(({ default: Hls }) => {
      if (disposed) return;
      if (Hls.isSupported()) {
        const hls = new Hls({ lowLatencyMode: false });
        detach = () => {
          hls.destroy();
          resetPlayer();
        };
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (data.fatal) fail("The HLS preview failed to load. Check the camera status and retry.");
        });
        hls.loadSource(url);
        hls.attachMedia(player);
        return;
      }
      if (player.canPlayType("application/vnd.apple.mpegurl")) {
        detach = resetPlayer;
        player.src = url;
        return;
      }
      fail("This browser does not support HLS playback.");
    }).catch(() => fail("Could not load the HLS player."));

    return () => {
      disposed = true;
      window.clearTimeout(timeout);
      player.removeEventListener("canplay", ready);
      player.removeEventListener("error", mediaError);
      detach();
    };
  }, [url, attempt]);

  return (
    <div className="grid gap-3">
      <video ref={element} className="aspect-video w-full rounded-md bg-muted" controls autoPlay muted playsInline aria-label="Camera preview" />
      {loading && <p role="status" className="text-sm text-muted-foreground">Connecting to the HLS stream…</p>}
      {message && (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p role="alert" className="text-sm text-destructive">{message}</p>
          <Button variant="outline" onClick={() => setAttempt((current) => current + 1)}>Retry preview</Button>
        </div>
      )}
    </div>
  );
}
