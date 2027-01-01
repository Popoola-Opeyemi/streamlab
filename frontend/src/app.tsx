import { useEffect, useRef, useState } from "react";
import {
  Copy,
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  Download,
  LoaderCircle,
  Moon,
  Play,
  Radio,
  Search,
  Settings2,
  Square,
  Sun,
  Video as VideoIcon,
  X,
} from "lucide-react";
import { CameraTable } from "@/components/camera-table";
import { DeleteDialog, DetailsDialog, PreviewDialog, SettingsDialog } from "@/components/dialogs";
import { UploadPanel, type UploadProgress } from "@/components/upload-panel";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { api, errorMessage, type Lifecycle, type StreamState } from "@/lib/api";
import { exportCameras, filterCameras, isActive } from "@/lib/cameras";
import { useInventory } from "@/lib/use-inventory";

type Panel = { id: number; kind: "rename" | "details" | "delete" | "preview" } | { kind: "settings" };
type Notice = { title: string; errors?: string[] };

function initialTheme() {
  try {
    const saved = localStorage.getItem("streamlab-theme");
    if (saved === "dark" || saved === "light") return saved;
  } catch {
    // The app also works with storage disabled.
  }
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function NoticeBar({ notice, onDismiss }: { notice: Notice; onDismiss: () => void }) {
  return (
    <Alert
      variant={notice.errors?.length ? "destructive" : "default"}
      role={notice.errors?.length ? "alert" : "status"}
      className="pr-12"
    >
      {notice.errors?.length ? <AlertCircle /> : <CheckCircle2 />}
      <AlertTitle>{notice.title}</AlertTitle>
      {notice.errors?.length ? (
        <AlertDescription>
          <ul className="grid max-h-40 list-disc gap-1 overflow-auto pl-4">
            {notice.errors.map((error, index) => (
              <li key={index}>{error}</li>
            ))}
          </ul>
        </AlertDescription>
      ) : null}
      <Button
        size="icon-sm"
        variant="ghost"
        className="absolute top-2 right-2"
        aria-label="Dismiss message"
        onClick={onDismiss}
      >
        <X />
      </Button>
    </Alert>
  );
}

async function copyText(value: string) {
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(value);
      return;
    } catch {
      // Permit copying on HTTP origins and when Clipboard API permission is denied.
    }
  }
  const textarea = document.createElement("textarea");
  textarea.value = value;
  textarea.readOnly = true;
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  const focused = document.activeElement;
  document.body.append(textarea);
  try {
    textarea.select();
    if (!document.execCommand("copy")) throw new Error("Select the RTSP address and copy it manually.");
  } finally {
    textarea.remove();
    if (focused instanceof HTMLElement) focused.focus();
  }
}

export function App() {
  const { cameras, health, feed, videoError, statusError, refresh } = useInventory();
  const [theme, setTheme] = useState(initialTheme);
  const [search, setSearch] = useState("");
  const [state, setState] = useState<StreamState | "active" | "all">("all");
  const [panel, setPanel] = useState<Panel>();
  const [uploadProgress, setUploadProgress] = useState<UploadProgress | null>(null);
  const [uploadNotice, setUploadNotice] = useState<Notice>();
  const [actionNotice, setActionNotice] = useState<Notice>();
  const [busy, setBusy] = useState(false);
  const actionLock = useRef(false);
  const [importing, setImporting] = useState(false);
  const uploadLock = useRef(false);
  const visible = filterCameras(cameras ?? [], search, state);
  const selectedCamera = panel && "id" in panel ? cameras?.find(({ id }) => panel.id === id) : undefined;

  useEffect(() => {
    document.documentElement.classList.toggle("dark", theme === "dark");
    try {
      localStorage.setItem("streamlab-theme", theme);
    } catch {
      /* optional persistence */
    }
  }, [theme]);

  async function upload(files: File[]) {
    if (uploadLock.current) return;
    uploadLock.current = true;
    setUploadNotice(undefined);
    setUploadProgress({ count: files.length, percent: null });
    try {
      const { videos, errors } = await api.upload(files, (percent) =>
        setUploadProgress({ count: files.length, percent }),
      );
      setUploadNotice({
        title: `Added ${videos.length} of ${files.length} ${files.length === 1 ? "video" : "videos"}`,
        errors: errors.map(({ filename, message }) => `${filename}: ${message}`),
      });
    } catch (cause) {
      setUploadNotice({ title: "Upload failed", errors: [errorMessage(cause)] });
    } finally {
      void refresh();
      uploadLock.current = false;
      setUploadProgress(null);
    }
  }

  async function importFolder() {
    if (uploadLock.current) return;
    uploadLock.current = true;
    setImporting(true);
    setUploadNotice(undefined);
    try {
      const { videos, errors } = await api.importVideos();
      setUploadNotice({
        title: `Imported ${videos.length} videos from the server folder`,
        errors: errors.map(({ filename, message }) => `${filename}: ${message}`),
      });
    } catch (cause) {
      setUploadNotice({ title: "Import failed", errors: [errorMessage(cause)] });
    } finally {
      uploadLock.current = false;
      setImporting(false);
      void refresh();
    }
  }

  async function run(action: Lifecycle, cameraId?: number) {
    if (actionLock.current) return;
    actionLock.current = true;
    setBusy(true);
    setActionNotice(undefined);
    const command = action[0].toUpperCase() + action.slice(1);
    try {
      if (cameraId !== undefined) {
        const stream = await api.lifecycle(cameraId, action);
        setActionNotice({
          title: `${command} requested for ${stream.path}`,
          errors: stream.error ? [stream.error] : undefined,
        });
      } else if (action !== "restart") {
        const { streams, errors } = await api.bulk(action);
        setActionNotice({
          title: `${command} requested for ${streams.length} ${streams.length === 1 ? "camera" : "cameras"}`,
          errors: errors.map(({ id, message }) => {
            const camera = cameras?.find((item) => item.id === id);
            return `${camera?.camera_name ?? `Camera ${id}`}: ${message}`;
          }),
        });
      }
    } catch (cause) {
      setActionNotice({ title: `${command} failed`, errors: [errorMessage(cause)] });
    } finally {
      await refresh();
      actionLock.current = false;
      setBusy(false);
    }
  }

  async function copy(url: string, all = false) {
    try {
      await copyText(url);
      setActionNotice({ title: all ? "All RTSP URLs copied" : "RTSP URL copied" });
    } catch {
      setActionNotice({
        title: "Could not copy the RTSP URL",
        errors: ["Select the address and copy it manually."],
      });
    }
  }

  const close = () => setPanel(undefined);
  function saved(title: string) {
    close();
    setActionNotice({ title });
    void refresh();
  }

  const active = cameras?.filter(({ stream }) => isActive(stream)).length;
  const stopped = cameras?.filter(({ stream }) => stream.state === "stopped").length;
  const healthy = health?.status === "ok" && health.rtsp_healthy;

  return (
    <div
      className="min-h-dvh"
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes("Files")) event.preventDefault();
      }}
      onDrop={(event) => {
        if (event.dataTransfer.types.includes("Files")) event.preventDefault();
      }}
    >
      <header className="border-b bg-card">
        <div className="mx-auto flex max-w-screen-2xl flex-wrap items-center justify-between gap-3 px-4 py-3.5 sm:px-8">
          <div className="flex items-center gap-2.5">
            <span className="grid size-8 place-items-center rounded-md bg-primary text-primary-foreground">
              <VideoIcon className="size-4" aria-hidden="true" />
            </span>
            <span className="text-base font-semibold tracking-tight">StreamLab</span>
          </div>
          <div className="flex flex-wrap items-center gap-4 text-sm text-muted-foreground tabular-nums">
            <span className={healthy ? "text-success" : "text-waiting"}>
              RTSP {health ? (healthy ? "healthy" : "degraded") : "unknown"}
            </span>
            <span>
              Total videos <strong>{cameras?.length ?? "—"}</strong>
            </span>
            <span>
              Active streams <strong>{active ?? "—"}</strong>
            </span>
            <span>
              Stopped streams <strong>{stopped ?? "—"}</strong>
            </span>
          </div>
          <div className="flex items-center gap-2">
            <Button
              variant="ghost"
              size="icon"
              aria-label={`Switch to ${theme === "dark" ? "light" : "dark"} mode`}
              onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
            >
              {theme === "dark" ? <Sun /> : <Moon />}
            </Button>
            <Button variant="outline" onClick={() => setPanel({ kind: "settings" })}>
              <Settings2 /> Network settings
            </Button>
          </div>
        </div>
      </header>

      <main className="mx-auto grid max-w-screen-2xl gap-4 px-4 py-5 sm:px-8">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-semibold tracking-tight">Camera streams</h1>
            <p className="mt-1 text-sm text-muted-foreground">
              Manage video sources and simulate RTSP cameras.
            </p>
          </div>
          <Badge variant="outline" className="gap-1.5" role="status">
            <Radio className="size-3" />{" "}
            {feed === "live" ? "Live updates" : feed === "polling" ? "Polling updates" : "Connecting…"}
          </Badge>
        </div>

        <UploadPanel
          importing={importing}
          onImport={importFolder}
          progress={uploadProgress}
          onFiles={(files) => void upload(files)}
        />
        {uploadNotice && <NoticeBar notice={uploadNotice} onDismiss={() => setUploadNotice(undefined)} />}
        {actionNotice && <NoticeBar notice={actionNotice} onDismiss={() => setActionNotice(undefined)} />}
        {(videoError || statusError) && (
          <Alert variant="destructive" role="alert" className="pr-24">
            <AlertCircle />
            <AlertTitle>
              {videoError ? "Could not load source videos" : "Could not update stream status"}
            </AlertTitle>
            <AlertDescription>{videoError || statusError}</AlertDescription>
            <Button
              className="absolute top-2 right-2"
              size="sm"
              variant="outline"
              onClick={() => void refresh()}
            >
              Retry
            </Button>
          </Alert>
        )}

        <section aria-labelledby="inventory-title" className="min-w-0">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <h2 id="inventory-title" className="text-lg font-semibold">
                Cameras
              </h2>
              {cameras && (
                <Badge variant="secondary">
                  {visible.length} / {cameras.length}
                </Badge>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                data-testid="start-all"
                size="sm"
                variant="outline"
                disabled={!cameras?.length || busy}
                onClick={() => void run("start")}
              >
                <Play /> Start All
              </Button>
              <Button
                data-testid="stop-all"
                size="sm"
                variant="outline"
                disabled={!cameras?.length || busy}
                onClick={() => void run("stop")}
              >
                <Square /> Stop All
              </Button>
              <Button
                data-testid="copy-all"
                size="sm"
                variant="outline"
                disabled={!cameras?.length}
                onClick={() => cameras && void copy(cameras.map((c) => c.stream.rtsp_url).join("\n"), true)}
              >
                <Copy /> Copy All RTSP URLs
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button size="sm" variant="outline" disabled={!visible.length}>
                    <Download /> Export <ChevronDown />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem onSelect={() => exportCameras(visible, "json")}>
                    Download visible cameras as JSON
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => exportCameras(visible, "csv")}>
                    Download visible cameras as CSV
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </div>
          <Card className="gap-0 py-0">
            <div className="flex flex-wrap items-center gap-2 border-b p-3">
              <div className="relative min-w-44 flex-1 sm:max-w-xs">
                <Search
                  className="pointer-events-none absolute top-2.5 left-2.5 size-4 text-muted-foreground"
                  aria-hidden="true"
                />
                <Input
                  type="search"
                  className="pl-8"
                  aria-label="Search cameras"
                  placeholder="Search cameras, files, or URLs"
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                />
              </div>
              <select
                className="field-select w-auto"
                aria-label="Filter by status"
                value={state}
                onChange={(event) => setState(event.target.value as typeof state)}
              >
                <option value="all">All statuses</option>
                <option value="active">Active</option>
                <option value="stopped">Stopped</option>
                <option value="error">Error</option>
              </select>
              {busy && (
                <span className="flex items-center gap-2 text-sm text-muted-foreground" role="status">
                  <LoaderCircle className="size-4 animate-spin" /> Updating cameras…
                </span>
              )}
            </div>
            {!cameras && !videoError ? (
              <div role="status" aria-label="Loading cameras" className="grid gap-2 p-3">
                {[1, 2, 3].map((i) => (
                  <div key={i} className="h-12 animate-pulse rounded-md bg-muted" />
                ))}
              </div>
            ) : visible.length ? (
              <CameraTable
                cameras={visible}
                busy={busy}
                onLifecycle={(id, action) => void run(action, id)}
                onOpen={(id, kind) => setPanel({ id, kind })}
                onCopy={(url) => void copy(url)}
              />
            ) : (
              <div
                className="grid min-h-28 place-items-center px-4 py-6 text-center text-sm text-muted-foreground"
                role="status"
              >
                {!cameras
                  ? videoError
                    ? "Camera list unavailable."
                    : "Loading cameras…"
                  : cameras.length
                    ? "No cameras match the current filters."
                    : "No cameras yet. Add a source video to get started."}
              </div>
            )}
          </Card>
        </section>
      </main>
      {panel?.kind === "settings" && (
        <SettingsDialog onClose={close} onSaved={() => saved("Network settings saved")} />
      )}
      {(panel?.kind === "details" || panel?.kind === "rename") && selectedCamera && (
        <DetailsDialog
          rename={panel.kind === "rename"}
          key={selectedCamera.id}
          camera={selectedCamera}
          onClose={close}
          onSaved={() => saved("Camera details saved")}
        />
      )}
      {panel?.kind === "delete" && selectedCamera && (
        <DeleteDialog camera={selectedCamera} onClose={close} onSaved={() => saved("Camera deleted")} />
      )}
      {panel?.kind === "preview" && selectedCamera && (
        <PreviewDialog camera={selectedCamera} onClose={close} />
      )}
    </div>
  );
}
