import { AlertTriangle, FileText, Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { FileContent } from "../../../../api/types";
import { formatBytes } from "../../../../lib/format";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { rawUrl } from "../../../../product/media/media";
import { useUi } from "../../../../product/state/ui";
import { Button } from "../../../../ui/controls";
import { api, readThreadFile } from "../../api";
import { openInEditor } from "../openInEditor";
import { FileEmpty, FileHeld } from "./ReadOnlyCodeView";

/** Hard limit fallback for `413 file_too_large` when `detail.limit_bytes` is absent. */
const FULL_LIMIT_BYTES = 32 * 1024 * 1024;

/** Mebibytes, one decimal only when the size has one: 14.2 MiB, 48 MiB. */
export function mib(bytes: number): string {
  const value = (bytes / 1_048_576).toFixed(1);
  return `${value.endsWith(".0") ? value.slice(0, -2) : value} MiB`;
}

const positive = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) && value > 0 ? value : null;

function refusal(detail: unknown): { limit: number | null; size: number | null } {
  const body = typeof detail === "object" && detail !== null ? (detail as Record<string, unknown>) : {};
  return { limit: positive(body.limit_bytes), size: positive(body.size) };
}

/** Notice shown once a large file is explicitly opened in full. */
export function OpenedInFull({ size }: { size: number }) {
  return (
    <div className="ed-banner" role="status">
      <Info size={14} aria-hidden />
      <div>
        <b>Opened in full · {mib(Number(size))}.</b> It may be slow to display.
      </div>
    </div>
  );
}

/** Guard for files exceeding the plain read cap; loads in full only on explicit request. */
export function LargeFile({
  threadId,
  path,
  file,
  repoId,
  onOpened,
}: {
  threadId: string;
  path: string;
  file: FileContent;
  repoId?: string;
  onOpened(whole: FileContent): void;
}) {
  const [phase, setPhase] = useState<"paused" | "opening" | "refused">("paused");
  const [failure, setFailure] = useState<string | null>(null);
  const [refused, setRefused] = useState<{ limit: number | null; size: number | null }>({ limit: null, size: null });
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const size = mib(Number(file.size));
  const openInFull = async () => {
    setPhase("opening");
    setFailure(null);
    try {
      const whole = await readThreadFile(threadId, path, undefined, repoId, true);
      if (alive.current) onOpened(whole);
    } catch (error) {
      if (!alive.current) return;
      const known = toFailure(error);
      if (known.code === "file_too_large") {
        setRefused(refusal(known.detail));
        setPhase("refused");
      } else {
        setPhase("paused");
        setFailure(known.message);
      }
    }
  };
  if (phase === "refused") {
    return (
      <FileHeld
        path={path}
        banner={
          <div className="ed-banner" data-tone="error" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <b>Too large to open here · {refused.size === null ? size : mib(refused.size)}.</b> Over the{" "}
              {mib(refused.limit ?? FULL_LIMIT_BYTES)} limit (413 file_too_large).
            </div>
          </div>
        }
      >
        This file can’t be opened here.
      </FileHeld>
    );
  }
  return (
    <FileHeld
      path={path}
      banner={
        failure === null ? (
          <div className="ed-banner" role="status">
            <Info size={14} aria-hidden />
            <div>
              <b>Not opened · {size}.</b> Over the {mib(Number(file.max_bytes))} limit, so nothing was read. Open anyway
              loads the whole file.
            </div>
            <div className="ed-banner-end">
              <Button small disabled={phase === "opening"} onClick={() => void openInFull()}>
                {phase === "opening" ? "Opening…" : "Open anyway"}
              </Button>
            </div>
          </div>
        ) : (
          <div className="ed-banner" data-tone="error" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <b>Could not open the whole file</b> {failure}
            </div>
            <div className="ed-banner-end">
              <Button small disabled={phase === "opening"} onClick={() => void openInFull()}>
                {phase === "opening" ? "Opening…" : "Try again"}
              </Button>
            </div>
          </div>
        )
      }
    >
      {failure === null
        ? "Nothing is shown until you open it in full."
        : "Nothing is shown. Try again to open it in full."}
    </FileHeld>
  );
}

/** Fallback view for non-text binary files that lack a dedicated preview. */
export function BinaryFile({
  threadId,
  path,
  size,
  repoId,
}: {
  threadId: string;
  path: string;
  size: number;
  repoId?: string;
}) {
  const editors = useAsync("editors", (signal) => api.editors(signal));
  const manager = (editors.data ?? []).find((one) => one.file_manager);
  const name = path.split("/").at(-1) ?? path;
  const reveal = async () => {
    if (!manager) return;
    try {
      await api.openInEditor(threadId, { path, editor: manager.id, ...(repoId === undefined ? {} : { repo_id: repoId }) });
    } catch (failure) {
      useUi.getState().pushToast(`Couldn't open it. ${toFailure(failure).message}`);
    }
  };
  return (
    <FileEmpty
      path={path}
      icon={<FileText size={22} aria-hidden />}
      title="Can’t show this file"
      actions={
        <>
          {manager ? (
            <Button tone="quiet" onClick={() => void reveal()}>
              Reveal in {manager.name}
            </Button>
          ) : null}
          <Button tone="quiet" onClick={() => void openInEditor(threadId, path, null, repoId)}>
            Open in External Editor
          </Button>
          <a className="btn btn-quiet" href={rawUrl(threadId, path, true, repoId)} download>
            Save file
          </a>
        </>
      }
    >
      {name} is a binary file ({formatBytes(size)}). Images, PDFs and archives preview in the file tab; this type has no
      preview.
    </FileEmpty>
  );
}
