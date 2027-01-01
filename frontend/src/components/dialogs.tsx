import { Choice, Toggle } from "@/components/ui/controls";
import { useEffect, useState } from "react";
import type { FormEvent, ReactNode } from "react";
import { AlertCircle } from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Preview } from "@/components/preview";
import { api, errorMessage, type Settings, type StreamMode, type Video } from "@/lib/api";
import { canPreview, stateLabels } from "@/lib/cameras";

type DialogProps = { onClose: () => void; onSaved: () => void };

function Panel({
  title,
  description,
  busy,
  onClose,
  children,
}: {
  title: string;
  description: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        className="max-h-[90dvh] overflow-y-auto sm:max-w-xl"
        showCloseButton={!busy}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onInteractOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        {children}
      </DialogContent>
    </Dialog>
  );
}

function FormError({ message }: { message: string }) {
  if (!message) return null;
  return (
    <Alert variant="destructive" role="alert">
      <AlertCircle />
      <AlertDescription>{message}</AlertDescription>
    </Alert>
  );
}

export function DetailsDialog({
  camera,
  onClose,
  onSaved,
  rename,
}: DialogProps & { camera: Video; rename: boolean }) {
  const { stream, metadata } = camera;
  const [cameraName, setCameraName] = useState(camera.camera_name);
  const [filename, setFilename] = useState(camera.filename);
  const [mode, setMode] = useState(stream.mode);
  const [compatibilityConversion, setCompatibilityConversion] = useState(stream.compatibility_conversion);
  const [convertAudio, setConvertAudio] = useState(stream.convert_audio);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function save(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    if (!cameraName.trim() || !filename.trim()) {
      setError("Enter both a camera name and a display filename.");
      return;
    }
    setBusy(true);
    setError("");
    try {
      await api.editVideo(
        camera.id,
        rename
          ? {
              camera_name: cameraName.trim(),
              filename: filename.trim(),
            }
          : {
              mode,
              compatibility_conversion: compatibilityConversion,
              convert_audio: convertAudio,
            },
      );
      onSaved();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Panel
      title={rename ? "Rename camera" : "Stream details and settings"}
      description={`${stream.path} · ${stateLabels[stream.state]}`}
      busy={busy}
      onClose={onClose}
    >
      {!rename && (
        <dl className="grid grid-cols-2 gap-x-4 gap-y-2 rounded-md border bg-muted/40 p-3 text-sm">
          <dt className="text-muted-foreground">Source video</dt>
          <dd>
            {metadata.width} × {metadata.height} · {Number(metadata.fps.toFixed(2))} FPS
          </dd>
          <dt className="text-muted-foreground">Codecs (video / audio)</dt>
          <dd>
            {metadata.video_codec} / {metadata.audio_codec ?? "None"}
          </dd>
          <dt className="text-muted-foreground">Duration</dt>
          <dd>{metadata.duration_seconds.toFixed(2)} seconds</dd>
          <dt className="text-muted-foreground">Size</dt>
          <dd>{metadata.size_bytes.toLocaleString()} bytes</dd>
          <dt className="text-muted-foreground">Publisher restarts</dt>
          <dd>{stream.restarts}</dd>
          <dt className="text-muted-foreground">Video stream copy</dt>
          <dd>{stream.video_copy === null ? "Unknown" : stream.video_copy ? "Yes" : "No"}</dd>
          <dt className="text-muted-foreground">Local RTSP URL</dt>
          <dd className="break-all font-mono text-xs">{stream.local_rtsp_url}</dd>
          <dt className="text-muted-foreground">Advertised RTSP URL</dt>
          <dd className="break-all font-mono text-xs">{stream.rtsp_url}</dd>
        </dl>
      )}
      {stream.error && <FormError message={stream.error} />}
      <form onSubmit={save} className="grid gap-4">
        <fieldset disabled={busy} className="grid min-w-0 gap-3">
          {rename ? (
            <>
              <label className="grid gap-1.5 text-sm font-medium">
                Camera name
                <Input required value={cameraName} onChange={(event) => setCameraName(event.target.value)} />
              </label>
              <label className="grid gap-1.5 text-sm font-medium">
                Display filename
                <Input required value={filename} onChange={(event) => setFilename(event.target.value)} />
              </label>
            </>
          ) : (
            <>
              <span className="text-sm font-medium">Publish mode</span>
              <Choice<StreamMode>
                label="Publish mode"
                value={mode}
                onChange={setMode}
                items={{ continuous: "Continuous", on_demand: "On demand" }}
              />
              <Toggle
                label="Compatibility conversion"
                checked={compatibilityConversion}
                onChange={setCompatibilityConversion}
              />
              <Toggle label="Convert audio" checked={convertAudio} onChange={setConvertAudio} />
            </>
          )}
        </fieldset>
        <FormError message={error} />
        <DialogFooter>
          <Button variant="outline" type="button" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={busy}>
            {busy ? "Saving…" : "Save changes"}
          </Button>
        </DialogFooter>
      </form>
    </Panel>
  );
}

export function DeleteDialog({ camera, onClose, onSaved }: DialogProps & { camera: Video }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function remove() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await api.deleteVideo(camera.id);
      onSaved();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Panel
      title={`Delete ${camera.camera_name}?`}
      description="This removes the camera and its stored source video."
      busy={busy}
      onClose={onClose}
    >
      <FormError message={error} />
      <DialogFooter>
        <Button variant="outline" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button variant="destructive" disabled={busy} onClick={remove}>
          {busy ? "Deleting…" : "Delete camera"}
        </Button>
      </DialogFooter>
    </Panel>
  );
}

export function PreviewDialog({ camera, onClose }: { camera: Video; onClose: () => void }) {
  const url = canPreview(camera.stream) ? camera.stream.preview_url : null;
  return (
    <Panel
      title={camera.camera_name}
      description={`Live HLS preview · ${camera.stream.path}`}
      onClose={onClose}
    >
      {url ? (
        <Preview url={url} />
      ) : (
        <p role="status" className="text-sm text-muted-foreground">
          {camera.stream.preview_url
            ? "Start the camera to open a live preview."
            : "HLS preview is unavailable on this server."}
        </p>
      )}
    </Panel>
  );
}

export function SettingsDialog({ onClose, onSaved }: DialogProps) {
  const [settings, setSettings] = useState<Settings>();
  const [host, setHost] = useState("");
  const [loadAttempt, setLoadAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    const controller = new AbortController();
    setError("");
    api
      .settings(controller.signal)
      .then((result) => {
        if (controller.signal.aborted) return;
        setSettings(result);
        setHost(result.advertised_host);
      })
      .catch((cause) => {
        if (!controller.signal.aborted) setError(errorMessage(cause));
      });
    return () => controller.abort();
  }, [loadAttempt]);

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!settings || busy) return;
    setBusy(true);
    setError("");
    try {
      await api.saveSettings(host.trim());
      onSaved();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Panel
      title="Network Configuration"
      description="Choose the interface address shown in camera RTSP URLs."
      busy={busy}
      onClose={onClose}
    >
      {settings ? (
        <form onSubmit={save} className="grid gap-4">
          <label className="grid gap-1.5 text-sm font-medium">
            Advertised host
            <Input
              list="interfaces"
              required
              disabled={busy}
              value={host}
              onChange={(event) => setHost(event.target.value)}
            />
            <datalist id="interfaces">
              {settings.interfaces.map(({ name, address }) => (
                <option key={name + address} value={address}>
                  {name}
                </option>
              ))}
            </datalist>
          </label>
          <div className="flex flex-wrap gap-2">
            {settings.interfaces.map(({ name, address }) => (
              <Button
                type="button"
                variant="outline"
                size="sm"
                key={name + address}
                disabled={busy}
                onClick={() => setHost(address)}
              >
                {name} · {address}
              </Button>
            ))}
          </div>
          <p className="text-sm text-muted-foreground">
            RTSP listens on <code>{settings.rtsp_host}</code>, port <code>{settings.rtsp_port}</code>. For
            IPv4 LAN access the server must listen on <code>0.0.0.0</code> or a LAN address.
          </p>
          <FormError message={error} />
          <DialogFooter>
            <Button variant="outline" disabled={busy} type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={busy || !host.trim() || host === settings.advertised_host}>
              {busy ? "Saving…" : "Save address"}
            </Button>
          </DialogFooter>
        </form>
      ) : error ? (
        <>
          <FormError message={error} />
          <DialogFooter>
            <Button onClick={() => setLoadAttempt((attempt) => attempt + 1)}>Retry</Button>
          </DialogFooter>
        </>
      ) : (
        <p role="status" className="text-sm text-muted-foreground">
          Loading interfaces…
        </p>
      )}
    </Panel>
  );
}
