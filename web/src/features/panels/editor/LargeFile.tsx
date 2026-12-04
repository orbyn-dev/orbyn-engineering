import { AlertTriangle, Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { FileContent } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { readThreadFile } from "../api";
import { EditorHeld } from "./EditorShell";

/** The service's hard limit on a read in full (`MAX_FULL_READ_BYTES`): a file over it is `413 file_too_large`. Only a fallback for a service whose refusal does not carry `detail.limit_bytes`. */
const FULL_LIMIT_BYTES = 32 * 1024 * 1024;

/** Mebibytes, one decimal only when the size has one: 14.2 MiB, 48 MiB. Never MB. */
export function mib(bytes: number): string {
  const value = (bytes / 1_048_576).toFixed(1);
  return `${value.endsWith(".0") ? value.slice(0, -2) : value} MiB`;
}

const positive = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) && value > 0 ? value : null);

/** The limit and size a `file_too_large` refusal carries in its free-form `detail`; either is null when absent or not a positive number. */
function refusal(detail: unknown): { limit: number | null; size: number | null } {
  const body = typeof detail === "object" && detail !== null ? (detail as Record<string, unknown>) : {};
  return { limit: positive(body.limit_bytes), size: positive(body.size) };
}

/** editor-large: the notice a file wears once it is open in full. */
export function OpenedInFull({ size }: { size: number }) {
  return (
    <div className="ed-banner" role="status">
      <Info size={14} aria-hidden />
      <div>
        <b>Opened in full · {mib(Number(size))}.</b> It may be slow to edit.
      </div>
    </div>
  );
}

/**
 * editor-large: a file over the plain read's cap opens nothing and says so (paused), asks for the whole file on request, and
 * says when the service refuses it (too large to open here). The read in full that works is handed to `onOpened`, which draws
 * it as any other file with its own notice.
 */
export function LargeFile({ threadId, path, file, repoId, onOpened }: { threadId: string; path: string; file: FileContent; /** Another repository of a multi-repository thread; absent is the thread's own checkout. */ repoId?: string; onOpened(whole: FileContent): void }) {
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
      <EditorHeld
        path={path}
        banner={
          <div className="ed-banner" data-tone="error" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <b>Too large to open here · {refused.size === null ? size : mib(refused.size)}.</b> Over the {mib(refused.limit ?? FULL_LIMIT_BYTES)} limit (413 file_too_large).
            </div>
          </div>
        }
      >
        This file can’t be opened here.
      </EditorHeld>
    );
  }
  return (
    <EditorHeld
      path={path}
      banner={
        failure === null ? (
          <div className="ed-banner" role="status">
            <Info size={14} aria-hidden />
            <div>
              <b>Not opened · {size}.</b> Over the {mib(Number(file.max_bytes))} limit, so nothing was read. Open anyway loads the whole file.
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
      {failure === null ? "Nothing is shown until you open it in full." : "Nothing is shown. Try again to open it in full."}
    </EditorHeld>
  );
}
