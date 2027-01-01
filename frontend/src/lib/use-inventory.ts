import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type Health, type Stream, type Video } from "./api";

type Feed = "connecting" | "live" | "polling";

export function useInventory() {
  const [videos, setVideos] = useState<Video[]>();
  const [streams, setStreams] = useState<Stream[]>();
  const [health, setHealth] = useState<Health>();
  const [feed, setFeed] = useState<Feed>("connecting");
  const [videoError, setVideoError] = useState("");
  const [statusError, setStatusError] = useState("");
  const videoRequest = useRef<AbortController | null>(null);
  const pollNow = useRef<(() => void) | null>(null);

  const refreshVideos = useCallback(async () => {
    videoRequest.current?.abort();
    const controller = new AbortController();
    videoRequest.current = controller;
    try {
      const snapshot = await api.videos(controller.signal);
      if (!controller.signal.aborted) {
        setVideos(snapshot);
        setVideoError("");
      }
    } catch (error) {
      if (!controller.signal.aborted) setVideoError(errorMessage(error));
    }
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    let source: EventSource | undefined;
    let polling = true;
    let poll: AbortController | undefined;
    let knownIds: string | undefined;

    function updateStreams(snapshot: Stream[]) {
      const ids = snapshot.map(({ id }) => id).sort((a, b) => a - b).join(",");
      if (knownIds !== undefined && ids !== knownIds) void refreshVideos();
      knownIds = ids;
      setStreams(snapshot);
      setStatusError("");
    }

    async function pollStreams() {
      if (!polling || poll) return;
      const pending = new AbortController();
      poll = pending;
      try {
        const snapshot = await api.streams(pending.signal);
        if (!pending.signal.aborted) updateStreams(snapshot);
      } catch (error) {
        if (!pending.signal.aborted) setStatusError(errorMessage(error));
      } finally {
        if (poll === pending) poll = undefined;
      }
    }

    async function refreshHealth() {
      try {
        const snapshot = await api.health(controller.signal);
        if (!controller.signal.aborted) setHealth(snapshot);
      } catch {
        if (!controller.signal.aborted) setHealth(undefined);
      }
    }

    pollNow.current = () => {
      // Replace a poll issued before a mutation finished.
      poll?.abort();
      poll = undefined;
      void pollStreams();
      void refreshHealth();
    };

    void refreshVideos();
    void pollStreams();
    void refreshHealth();
    const statusTimer = window.setInterval(pollStreams, 3_000);
    const metadataTimer = window.setInterval(refreshVideos, 15_000);
    const healthTimer = window.setInterval(refreshHealth, 10_000);

    function enterFallback() {
      polling = true;
      setFeed("polling");
      void pollStreams();
    }

    const connectionTimer = window.setTimeout(() => {
      if (polling) enterFallback();
    }, 4_000);

    if (typeof EventSource !== "undefined") {
      source = new EventSource(api.events);
      source.addEventListener("status", (event: MessageEvent<string>) => {
        try {
          const snapshot = JSON.parse(event.data) as Stream[];
          if (!Array.isArray(snapshot)) throw new Error("Invalid status snapshot");
          polling = false;
          poll?.abort();
          poll = undefined;
          updateStreams(snapshot);
          setFeed("live");
        } catch {
          enterFallback();
        }
      });
      source.addEventListener("error", enterFallback);
    } else {
      enterFallback();
    }

    return () => {
      source?.close();
      controller.abort();
      poll?.abort();
      videoRequest.current?.abort();
      pollNow.current = null;
      window.clearTimeout(connectionTimer);
      window.clearInterval(statusTimer);
      window.clearInterval(metadataTimer);
      window.clearInterval(healthTimer);
    };
  }, [refreshVideos]);

  const refresh = useCallback(() => {
    pollNow.current?.();
    return refreshVideos();
  }, [refreshVideos]);

  const liveById = new Map(streams?.map((stream) => [stream.id, stream]));
  return {
    cameras: videos?.map((video) => ({ ...video, stream: liveById.get(video.id) ?? video.stream })),
    health,
    feed,
    videoError,
    statusError,
    refresh,
  };
}
