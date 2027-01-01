export type StreamState = "stopped" | "starting" | "waiting_for_clients" | "streaming" | "stopping" | "error";
export type StreamMode = "continuous" | "on_demand";
export type Lifecycle = "start" | "stop" | "restart";

export interface Stream {
  id: number;
  path: string;
  rtsp_url: string;
  local_rtsp_url: string;
  preview_url: string | null;
  state: StreamState;
  readers: number;
  error: string | null;
  restarts: number;
  video_copy: boolean | null;
  mode: StreamMode;
  compatibility_conversion: boolean;
  convert_audio: boolean;
}

export interface Video {
  id: number;
  filename: string;
  camera_name: string;
  metadata: {
    duration_seconds: number;
    width: number;
    height: number;
    fps: number;
    video_codec: string;
    audio_codec: string | null;
    size_bytes: number;
  };
  thumbnail_url: string | null;
  stream: Stream;
}

export type VideoPatch = Partial<
  Pick<Video, "camera_name" | "filename"> &
    Pick<Stream, "mode" | "compatibility_conversion" | "convert_audio">
>;

export interface Health {
  status: "ok" | "degraded";
  rtsp_healthy: boolean;
}

export interface Settings {
  advertised_host: string;
  rtsp_host: string;
  rtsp_port: number;
  interfaces: { name: string; address: string }[];
}

interface ItemError {
  code: string;
  message: string;
}

interface ErrorResponse {
  error?: ItemError;
}

interface UploadResult {
  videos: Video[];
  errors: (ItemError & { filename: string })[];
}

interface BulkResult {
  streams: Stream[];
  errors: (ItemError & { id: number })[];
}

function responseError(body: ErrorResponse | null, status: number) {
  return new Error(body?.error?.message || `Request failed (HTTP ${status}).`);
}

async function request<T>(path: string, options?: RequestInit): Promise<T> {
  const response = await fetch(`/api${path}`, {
    ...options,
    cache: "no-store",
  });
  if (!response.ok) {
    throw responseError(await response.json().catch(() => null), response.status);
  }
  if (response.status === 204) return undefined as T;
  return response.json();
}

function patch(body: VideoPatch | { advertised_host: string }): RequestInit {
  return {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  };
}

function upload(files: File[], onProgress: (progress: number | null) => void): Promise<UploadResult> {
  return new Promise((resolve, reject) => {
    const form = new FormData();
    for (const file of files) form.append("files", file);

    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/api/videos");
    xhr.responseType = "json";
    xhr.upload.onprogress = (event) => {
      onProgress(event.lengthComputable ? Math.round((event.loaded / event.total) * 100) : null);
    };
    xhr.upload.onload = () => onProgress(100);
    xhr.onerror = () => reject(new Error("Could not reach StreamLab. Check the server and try again."));
    xhr.onabort = () => reject(new Error("Upload canceled."));
    xhr.onload = () => {
      if (xhr.status !== 201) reject(responseError(xhr.response, xhr.status));
      else if (!xhr.response) reject(new Error("The server returned an invalid upload result."));
      else resolve(xhr.response);
    };
    xhr.send(form);
  });
}

export const api = {
  events: "/api/events",
  importVideos: (filenames?: string[]) =>
    request<UploadResult>("/videos/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ filenames }),
    }),
  video: (id: number) => request<Video>(`/videos/${id}`),
  stream: (id: number) => request<Stream>(`/streams/${id}`),
  health: (signal?: AbortSignal) => request<Health>("/health", { signal }),
  videos: (signal?: AbortSignal) => request<Video[]>("/videos", { signal }),
  streams: (signal?: AbortSignal) => request<Stream[]>("/streams", { signal }),
  settings: (signal?: AbortSignal) => request<Settings>("/settings", { signal }),
  saveSettings: (advertised_host: string) => request<Settings>("/settings", patch({ advertised_host })),
  editVideo: (id: number, changes: VideoPatch) => request<Video>(`/videos/${id}`, patch(changes)),
  deleteVideo: (id: number) => request<void>(`/videos/${id}`, { method: "DELETE" }),
  lifecycle: (id: number, action: Lifecycle) =>
    request<Stream>(`/streams/${id}/${action}`, { method: "POST" }),
  bulk: (action: "start" | "stop") => request<BulkResult>(`/streams/${action}-all`, { method: "POST" }),
  upload,
};

export function errorMessage(error: unknown) {
  if (error instanceof TypeError) return "Could not reach StreamLab. Check the server and try again.";
  return error instanceof Error ? error.message : "Something went wrong. Try again.";
}
