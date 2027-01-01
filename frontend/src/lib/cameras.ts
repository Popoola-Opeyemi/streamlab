import type { Stream, StreamState, Video } from "./api";

export const stateLabels: Record<StreamState, string> = {
  stopped: "Stopped",
  starting: "Starting",
  waiting_for_clients: "Waiting for clients",
  streaming: "Streaming",
  stopping: "Stopping",
  error: "Error",
};

export function canPreview(stream: Stream) {
  return stream.preview_url !== null &&
    (stream.state === "streaming" || stream.state === "waiting_for_clients");
}

export function filterCameras(cameras: Video[], search: string, state: StreamState | "all") {
  const query = search.trim().toLowerCase();
  return cameras.filter((camera) =>
    (state === "all" || camera.stream.state === state) &&
    [camera.camera_name, camera.filename, camera.stream.path, camera.stream.rtsp_url, camera.metadata.video_codec]
      .some((value) => value.toLowerCase().includes(query)),
  );
}

export function exportCameras(cameras: Video[], format: "json" | "csv") {
  const url = URL.createObjectURL(new Blob(
    [format === "json" ? JSON.stringify(cameras, null, 2) : cameraCsv(cameras)],
    { type: format === "json" ? "application/json" : "text/csv;charset=utf-8" },
  ));
  const link = document.createElement("a");
  link.href = url;
  link.download = `streamlab-cameras.${format}`;
  document.body.append(link);
  link.click();
  link.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function cameraCsv(cameras: Video[]) {
  const headers = [
    "id", "camera_name", "filename", "path", "width", "height", "fps",
    "video_codec", "audio_codec", "duration_seconds", "size_bytes", "state",
    "readers", "rtsp_url", "local_rtsp_url", "mode",
  ];
  const rows = cameras.map(({ id, camera_name, filename, metadata, stream }) => [
    id, camera_name, filename, stream.path, metadata.width, metadata.height, metadata.fps,
    metadata.video_codec, metadata.audio_codec ?? "", metadata.duration_seconds, metadata.size_bytes,
    stream.state, stream.readers, stream.rtsp_url, stream.local_rtsp_url, stream.mode,
  ]);
  return [headers.join(","), ...rows.map((row) => row.map(csvCell).join(","))].join("\r\n") + "\r\n";
}

function csvCell(value: string | number) {
  if (typeof value === "number") return String(value);
  // Prevent spreadsheet apps from executing formulas in user-supplied names.
  const safe = /^(?:\s*[=+@-]|[\t\r\n])/.test(value) ? "'" + value : value;
  return '"' + safe.replaceAll('"', '""') + '"';
}
