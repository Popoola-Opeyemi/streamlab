import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage, type Stream } from "./api";

type Feed = "connecting" | "live" | "polling";

export function useInventory() {
  const client = useQueryClient();
  const [feed, setFeed] = useState<Feed>("connecting");
  const videos = useQuery({
    queryKey: ["videos"],
    queryFn: ({ signal }) => api.videos(signal),
    refetchInterval: 15_000,
  });
  const health = useQuery({
    queryKey: ["health"],
    queryFn: ({ signal }) => api.health(signal),
    refetchInterval: 10_000,
  });
  const streams = useQuery({
    queryKey: ["streams"],
    queryFn: ({ signal }) => api.streams(signal),
    enabled: feed !== "live",
    refetchInterval: feed === "live" ? false : 3_000,
  });

  useEffect(() => {
    const fallback = () => setFeed("polling");
    if (typeof EventSource === "undefined") {
      fallback();
      return;
    }
    const source = new EventSource(api.events);
    const timeout = window.setTimeout(fallback, 4_000);
    source.addEventListener("error", fallback);
    source.addEventListener("status", (event: MessageEvent<string>) => {
      try {
        const snapshot: Stream[] = JSON.parse(event.data);
        if (!Array.isArray(snapshot)) throw new Error("Invalid stream list");
        window.clearTimeout(timeout);
        // Never let an older in-flight poll replace a new event.
        void client.cancelQueries({ queryKey: ["streams"] });
        const previous = client.getQueryData<Stream[]>(["streams"]);
        const ids = new Set(snapshot.map((s) => s.id));
        if (previous && (previous.length !== ids.size || previous.some((s) => !ids.has(s.id)))) {
          void client.invalidateQueries({ queryKey: ["videos"] });
        }
        client.setQueryData(["streams"], snapshot);
        setFeed("live");
      } catch {
        fallback();
      }
    });
    return () => {
      window.clearTimeout(timeout);
      source.close();
    };
  }, [client]);

  const liveById = new Map(streams.data?.map((stream) => [stream.id, stream]));
  return {
    cameras: videos.data?.map((video) => ({ ...video, stream: liveById.get(video.id) ?? video.stream })),
    health: health.isError ? undefined : health.data,
    feed,
    videoError: videos.error ? errorMessage(videos.error) : "",
    statusError: streams.error ? errorMessage(streams.error) : "",
    refresh: () => Promise.all([videos.refetch(), streams.refetch(), health.refetch()]),
  };
}
