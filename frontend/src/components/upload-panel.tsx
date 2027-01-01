import { useId, useRef, useState } from "react";
import { CloudUpload, FolderInput, Film, LoaderCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";

export interface UploadProgress {
  count: number;
  percent: number | null;
}

export function UploadPanel({
  progress,
  onFiles,
  onImport,
  importing,
}: {
  importing: boolean;
  onImport: () => void;
  progress: UploadProgress | null;
  onFiles: (files: File[]) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const label = useId();
  const dragDepth = useRef(0);
  const [dragging, setDragging] = useState(false);

  return (
    <Card
      className="border-dashed py-3 data-[dragging=true]:border-primary data-[dragging=true]:bg-primary/10"
      data-dragging={dragging}
      aria-labelledby={label}
      onDragEnter={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        dragDepth.current += 1;
        setDragging(!progress && !importing);
      }}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = progress ? "none" : "copy";
      }}
      onDragLeave={() => {
        dragDepth.current = Math.max(0, dragDepth.current - 1);
        if (dragDepth.current === 0) setDragging(false);
      }}
      onDrop={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        dragDepth.current = 0;
        setDragging(false);
        if (!progress && !importing && event.dataTransfer.files.length)
          onFiles(Array.from(event.dataTransfer.files));
      }}
    >
      <CardContent className="px-5">
        <div className="flex flex-wrap items-center gap-4">
          <div className="grid size-10 shrink-0 place-items-center rounded-md border bg-muted text-foreground">
            {progress ? <LoaderCircle className="size-4 animate-spin" /> : <Film className="size-4" />}
          </div>
          <div className="min-w-0 flex-1">
            <h2 id={label} className="text-sm font-semibold">
              Add source videos
            </h2>
            <p className="text-sm text-muted-foreground">Drop MP4, MOV, MKV, AVI or WebM files here.</p>
          </div>
          <input
            ref={input}
            type="file"
            data-testid="upload-input"
            accept=".mp4,.mov,.mkv,.avi,.webm"
            multiple
            hidden
            aria-label="Source video files"
            onChange={(event) => {
              const files = Array.from(event.currentTarget.files ?? []);
              event.currentTarget.value = "";
              if (files.length && !progress) onFiles(files);
            }}
          />
          <Button disabled={progress !== null || importing} onClick={() => input.current?.click()}>
            <CloudUpload /> Upload Videos
          </Button>
          <Button
            variant="outline"
            disabled={!!progress || importing}
            onClick={onImport}
            title="Import supported videos from the server import directory"
          >
            <FolderInput /> {importing ? "Importing…" : "Import Folder"}
          </Button>
        </div>
        {progress && (
          <div className="mt-4 grid gap-2">
            <p className="flex justify-between text-sm text-muted-foreground" role="status">
              <span>
                {progress.percent === 100
                  ? "Processing videos…"
                  : `Uploading ${progress.count} ${progress.count === 1 ? "file" : "files"}…`}
              </span>
              {progress.percent !== null && <span>{progress.percent}%</span>}
            </p>
            <progress
              aria-label="Upload progress"
              className="h-2 w-full accent-primary"
              max={100}
              value={progress.percent ?? undefined}
            />
          </div>
        )}
      </CardContent>
    </Card>
  );
}
