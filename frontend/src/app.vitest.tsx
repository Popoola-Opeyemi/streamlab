import "@testing-library/jest-dom/vitest";
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { App } from "./app";
import { api, type Video } from "./lib/api";

function camera(id: number, name: string, state: Video["stream"]["state"]): Video {
  const path = "camera-0" + id;
  return {
    id,
    camera_name: name,
    filename: name + ".mp4",
    thumbnail_url: null,
    metadata: {
      width: 1920,
      height: 1080,
      fps: 25,
      video_codec: "h264",
      audio_codec: id === 1 ? "aac" : null,
      size_bytes: 1024,
      duration_seconds: 5,
    },
    stream: {
      id,
      path,
      state,
      readers: 0,
      error: null,
      restarts: 0,
      video_copy: true,
      mode: "continuous",
      compatibility_conversion: false,
      convert_audio: false,
      rtsp_url: "rtsp://camera.local:8554/" + path,
      local_rtsp_url: "rtsp://127.0.0.1:8554/" + path,
      preview_url: "/api/preview/" + path + "/index.m3u8",
    },
  };
}
const lobby = camera(1, "Lobby", "stopped");
const yard = camera(2, "Yard", "waiting_for_clients");

function dashboard(videos = [lobby, yard]) {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  const user = userEvent.setup();
  vi.spyOn(api, "videos").mockResolvedValue(videos);
  vi.spyOn(api, "streams").mockResolvedValue(videos.map((v) => v.stream));
  vi.spyOn(api, "health").mockResolvedValue({ status: "ok", rtsp_healthy: true });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <App />
    </QueryClientProvider>,
  );
  return user;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("shows health, metadata and armed cameras without opening any HLS player", async () => {
  dashboard();
  expect(await screen.findByText("RTSP healthy")).toBeVisible();
  expect(await screen.findByTestId("video-row-1")).toHaveTextContent("h264 / aac");
  expect(screen.getByTestId("status-2")).toHaveTextContent("Waiting for clients");
  expect(document.querySelector("video")).toBeNull();
});

it("offers upload in an empty inventory", async () => {
  dashboard([]);
  expect(await screen.findByText(/No cameras yet/)).toBeVisible();
  expect(screen.getByTestId("upload-input")).toHaveAttribute("multiple");
  expect(screen.getByTestId("start-all")).toBeDisabled();
});

it("combines codec, path and active filters", async () => {
  const user = dashboard();
  await screen.findByText("Lobby");
  const search = screen.getByRole("searchbox");
  await user.type(search, "AAC");
  expect(screen.queryByText("Yard")).toBeNull();
  await user.selectOptions(screen.getByLabelText("Filter by status"), "active");
  expect(screen.getByText(/No cameras match/)).toBeVisible();
  await user.clear(search);
  await user.type(search, "camera-02");
  expect(screen.getByText("Yard")).toBeVisible();
  expect(screen.queryByText("Lobby")).toBeNull();
});

it("copies individual and all advertised URLs", async () => {
  const user = dashboard();
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
  await user.click(await screen.findByTestId("copy-url-1"));
  expect(write).toHaveBeenCalledWith(lobby.stream.rtsp_url);
  expect(await screen.findByText("RTSP URL copied")).toBeVisible();
  await user.click(screen.getByTestId("copy-all"));
  expect(write).toHaveBeenLastCalledWith([lobby.stream.rtsp_url, yard.stream.rtsp_url].join("\n"));
});

it("requests start and stop individually and in bulk", async () => {
  const lifecycle = vi.spyOn(api, "lifecycle").mockResolvedValue(lobby.stream);
  const bulk = vi.spyOn(api, "bulk").mockResolvedValue({ streams: [], errors: [] });
  const user = dashboard();
  for (const [name, id, action] of [
    ["Start Lobby", 1, "start"],
    ["Stop Yard", 2, "stop"],
  ] as const) {
    const button = await screen.findByRole("button", { name });
    await waitFor(() => expect(button).toBeEnabled());
    await user.click(button);
    expect(lifecycle).toHaveBeenCalledWith(id, action);
  }
  for (const action of ["start", "stop"]) {
    const button = screen.getByTestId(action + "-all");
    await waitFor(() => expect(button).toBeEnabled());
    await user.click(button);
    expect(bulk).toHaveBeenCalledWith(action);
  }
});

it("applies status snapshots and resumes polling on disconnect", async () => {
  const events = new EventTarget();
  vi.stubGlobal(
    "EventSource",
    class {
      addEventListener = events.addEventListener.bind(events);
      close() {}
    },
  );
  dashboard();
  await screen.findByText("Lobby");
  act(() => {
    events.dispatchEvent(
      new MessageEvent("status", {
        data: JSON.stringify([{ ...lobby.stream, state: "streaming" }, yard.stream]),
      }),
    );
  });
  await waitFor(() => expect(screen.getByTestId("status-1")).toHaveTextContent("Streaming"));
  const before = vi.mocked(api.streams).mock.calls.length;
  act(() => {
    events.dispatchEvent(new Event("error"));
  });
  expect(await screen.findByText("Polling updates")).toBeVisible();
  await waitFor(() => expect(vi.mocked(api.streams).mock.calls.length).toBeGreaterThan(before));
});

it("sends only conversion and mode fields from stream details", async () => {
  const edit = vi.spyOn(api, "editVideo").mockResolvedValue(lobby);
  const user = dashboard();
  await user.click(await screen.findByText("Lobby"));
  expect(screen.getByRole("dialog")).toHaveTextContent(lobby.stream.local_rtsp_url);
  await user.click(screen.getByRole("switch", { name: "Convert audio" }));
  await user.click(screen.getByRole("button", { name: "Save changes" }));
  expect(edit).toHaveBeenCalledWith(1, {
    mode: "continuous",
    compatibility_conversion: false,
    convert_audio: true,
  });
});

it("edits the advertised host while showing listener information", async () => {
  const settings = { rtsp_host: "0.0.0.0", rtsp_port: 8554, advertised_host: "localhost", interfaces: [] };
  vi.spyOn(api, "settings").mockResolvedValue(settings);
  const save = vi.spyOn(api, "saveSettings").mockResolvedValue(settings);
  const user = dashboard();
  await user.click(screen.getByRole("button", { name: "Network settings" }));
  const input = await screen.findByLabelText("Advertised host");
  expect(screen.getByRole("dialog")).toHaveTextContent("8554");
  await user.clear(input);
  await user.type(input, "lab.local");
  await user.click(screen.getByRole("button", { name: "Save address" }));
  expect(save).toHaveBeenCalledWith("lab.local");
});

it.each(["Preview", "Delete camera", "Rename"])("opens %s without mutating the camera", async (name) => {
  const remove = vi.spyOn(api, "deleteVideo").mockResolvedValue(undefined);
  const user = dashboard();
  await user.click(await screen.findByRole("button", { name: "Actions for Lobby" }));
  await user.click(await screen.findByRole("menuitem", { name }));
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent(
    name === "Preview" ? "Start the camera" : name === "Rename" ? "Rename camera" : "Delete Lobby?",
  );
  expect(remove).not.toHaveBeenCalled();
  expect(document.querySelector("video")).toBeNull();
});

it("reports partial upload failures by filename", async () => {
  const upload = vi.spyOn(api, "upload").mockResolvedValue({
    videos: [lobby],
    errors: [{ filename: "bad.mp4", code: "invalid", message: "Invalid video" }],
  });
  dashboard([]);
  fireEvent.change(screen.getByTestId("upload-input"), {
    target: { files: [new File([], "Lobby.mp4"), new File([], "bad.mp4")] },
  });
  expect(await screen.findByText("bad.mp4: Invalid video")).toBeVisible();
  expect(upload).toHaveBeenCalledOnce();
});

it("imports the configured server directory and surfaces per-file errors", async () => {
  const importVideos = vi.spyOn(api, "importVideos").mockResolvedValue({
    videos: [],
    errors: [{ filename: "missing.mov", code: "invalid", message: "Cannot read file" }],
  });
  const user = dashboard([]);
  await user.click(screen.getByRole("button", { name: "Import Folder" }));
  expect(importVideos).toHaveBeenCalledWith();
  expect(await screen.findByText("missing.mov: Cannot read file")).toBeVisible();
});
