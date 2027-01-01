import { Copy, Ellipsis, FileVideo2, Play, RotateCw, Square, Trash2, Video as VideoIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tip } from "@/components/ui/controls";
import { stateLabels } from "@/lib/cameras";
import type { Lifecycle, Video } from "@/lib/api";

type CameraPanel = "rename" | "details" | "preview" | "delete";

interface CameraTableProps {
  cameras: Video[];
  busy: boolean;
  onLifecycle: (id: number, action: Lifecycle) => void;
  onOpen: (id: number, panel: CameraPanel) => void;
  onCopy: (url: string) => void;
}

export function CameraTable({ cameras, busy, onLifecycle, onOpen, onCopy }: CameraTableProps) {
  return (
    <Table aria-label="Cameras" className="min-w-max">
      <TableHeader className="bg-muted/50">
        <TableRow>
          <TableHead className="pl-4">Camera / source</TableHead>
          <TableHead>Resolution</TableHead>
          <TableHead className="text-right">FPS</TableHead>
          <TableHead>Codec</TableHead>
          <TableHead>Status</TableHead>
          <TableHead className="text-right">Clients</TableHead>
          <TableHead>RTSP URL</TableHead>
          <TableHead className="pr-4 text-right">Actions</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {cameras.map((camera) => {
          const { id, camera_name: name, filename, thumbnail_url, metadata, stream } = camera;
          const transitioning = stream.state === "starting" || stream.state === "stopping";
          const inactive = stream.state === "stopped" || stream.state === "error";
          return (
            <TableRow key={id} data-testid={`video-row-${id}`}>
              <TableCell className="py-3 pl-4">
                <div className="flex items-center gap-3">
                  <div className="relative flex size-11 shrink-0 items-center justify-center overflow-hidden rounded-md border bg-muted text-muted-foreground">
                    <FileVideo2 aria-hidden="true" className="size-4" />
                    {thumbnail_url && (
                      <img
                        className="absolute inset-0 size-full object-cover"
                        src={thumbnail_url}
                        alt=""
                        loading="lazy"
                        key={thumbnail_url}
                        onError={(event) => {
                          event.currentTarget.hidden = true;
                        }}
                      />
                    )}
                  </div>
                  <div className="min-w-0">
                    <button
                      type="button"
                      className="max-w-44 truncate text-left font-medium hover:underline"
                      title={name}
                      onClick={() => onOpen(id, "details")}
                    >
                      {name}
                    </button>
                    <p className="max-w-44 truncate text-xs text-muted-foreground" title={filename}>
                      {filename}
                    </p>
                  </div>
                </div>
              </TableCell>
              <TableCell className="font-mono text-xs tabular-nums">
                {metadata.width} × {metadata.height}
              </TableCell>
              <TableCell className="text-right font-mono text-xs tabular-nums">
                {Number(metadata.fps.toFixed(2))}
              </TableCell>
              <TableCell className="font-mono text-xs">
                {metadata.video_codec} / {metadata.audio_codec ?? "—"}
              </TableCell>
              <TableCell>
                <Badge
                  data-testid={`status-${id}`}
                  variant="outline"
                  data-state={stream.state}
                  className="stream-state"
                >
                  {stateLabels[stream.state]}
                </Badge>
                {stream.error && (
                  <p className="max-w-40 truncate text-xs text-destructive" title={stream.error}>
                    {stream.error}
                  </p>
                )}
              </TableCell>
              <TableCell className="text-right font-mono text-xs tabular-nums">{stream.readers}</TableCell>
              <TableCell>
                <div className="flex items-center gap-1">
                  <code
                    className="max-w-56 select-all truncate text-xs text-muted-foreground"
                    title={stream.rtsp_url}
                  >
                    {stream.rtsp_url}
                  </code>
                  <Tip text="Copy RTSP URL">
                    <Button
                      data-testid={`copy-url-${id}`}
                      size="icon-sm"
                      variant="ghost"
                      aria-label={`Copy RTSP URL for ${name}`}
                      onClick={() => onCopy(stream.rtsp_url)}
                    >
                      <Copy />
                    </Button>
                  </Tip>
                </div>
              </TableCell>
              <TableCell className="pr-4">
                <div className="flex justify-end gap-1">
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label={`${inactive ? "Start" : "Stop"} ${name}`}
                    disabled={busy || transitioning}
                    onClick={() => onLifecycle(id, inactive ? "start" : "stop")}
                  >
                    {inactive ? <Play /> : <Square />}
                  </Button>
                  <DropdownMenu>
                    <DropdownMenuTrigger asChild>
                      <Button size="icon-sm" variant="ghost" aria-label={`Actions for ${name}`}>
                        <Ellipsis />
                      </Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      <DropdownMenuItem onSelect={() => onOpen(id, "details")}>View details</DropdownMenuItem>
                      <DropdownMenuItem onSelect={() => onOpen(id, "rename")}>Rename</DropdownMenuItem>
                      <DropdownMenuItem
                        disabled={busy || transitioning || !inactive}
                        onSelect={() => onLifecycle(id, "start")}
                      >
                        <Play /> Start
                      </DropdownMenuItem>
                      <DropdownMenuItem
                        disabled={busy || transitioning || inactive}
                        onSelect={() => onLifecycle(id, "stop")}
                      >
                        <Square /> Stop
                      </DropdownMenuItem>
                      <DropdownMenuItem onSelect={() => onOpen(id, "preview")}>
                        <VideoIcon /> Preview
                      </DropdownMenuItem>
                      <DropdownMenuItem
                        disabled={busy || transitioning}
                        onSelect={() => onLifecycle(id, "restart")}
                      >
                        <RotateCw /> Restart
                      </DropdownMenuItem>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        variant="destructive"
                        disabled={busy}
                        onSelect={() => onOpen(id, "delete")}
                      >
                        <Trash2 /> Delete camera
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>
              </TableCell>
            </TableRow>
          );
        })}
      </TableBody>
    </Table>
  );
}
