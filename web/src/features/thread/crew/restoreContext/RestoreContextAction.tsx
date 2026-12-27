// K9-a worker action: "Restore context…" appears only for a trusted worker whose recorded-item
// candidates probe succeeds (or that already has a pending/applied/etc. selection). The probe is a
// Local read; it never starts a run and never reads provider history.
import { useEffect, useId, useState } from "react";
import { getRestoreCandidates, restoreStateLine, restoreSummaryOf } from "./restoreContext";
import { RestoreContextDialog } from "./RestoreContextDialog";

interface RestoreContextActionProps {
  threadId: string | null | undefined;
  worker: unknown;
  trusted: boolean;
  onChanged?(): void;
  showStateLine?: boolean;
  className?: string;
}

export function RestoreContextAction(props: RestoreContextActionProps) {
  const { trusted, threadId, worker } = props;
  const raw = worker as { worker_thread_id?: unknown; context?: unknown } | null;
  const workerThreadId = raw?.worker_thread_id;
  if (!trusted || !threadId || typeof workerThreadId !== "string" || !workerThreadId.trim()) return null;
  // Keep the probe and open dialog scoped to one trusted parent/worker pair.
  return (
    <WorkerRestoreAction
      key={JSON.stringify([threadId, workerThreadId])}
      {...props}
      threadId={threadId}
      workerThreadId={workerThreadId}
      hasContext={Boolean(raw?.context)}
    />
  );
}

function WorkerRestoreAction({
  threadId, workerThreadId, worker, hasContext, onChanged, showStateLine = true, className,
}: RestoreContextActionProps & { threadId: string; workerThreadId: string; hasContext: boolean }) {
  const restore = restoreSummaryOf(worker);
  const [available, setAvailable] = useState<"unknown" | "yes" | "no">(restore ? "yes" : "unknown");
  const [open, setOpen] = useState(false);
  const dialogId = "restore-dialog-" + useId().replace(/[^A-Za-z0-9_-]/g, "");
  const stateKey = restore ? restore.state + ":" + restore.selectionId : "";

  useEffect(() => {
    if (restore) {
      setAvailable("yes");
      return;
    }
    if (!hasContext) {
      setAvailable("no");
      return;
    }
    let alive = true;
    const abort = new AbortController();
    setAvailable("unknown");
    getRestoreCandidates(threadId, workerThreadId, abort.signal)
      .then((result) => {
        if (alive) setAvailable(result.candidates.length > 0 || result.total > 0 ? "yes" : "no");
      })
      .catch(() => {
        if (alive) setAvailable("no");
      });
    return () => {
      alive = false;
      abort.abort();
    };
  }, [threadId, workerThreadId, hasContext, stateKey, restore]);

  if (available !== "yes") return null;

  return (
    <div className={"crew-restore-action-wrap" + (className ? " " + className : "")} data-restore-action-wrap={workerThreadId}>
      {restore && showStateLine ? (
        <small className="crew-restore-state-line" data-restore-state={restore.state} data-restore-state-line={restore.state}>
          {restoreStateLine(restore)}
        </small>
      ) : null}
      <button
        type="button"
        className="crew-restore-action"
        data-restore-action={workerThreadId}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={dialogId}
        onClick={() => setOpen(true)}
      >
        Restore context…
      </button>
      {open ? (
        <RestoreContextDialog
          id={dialogId}
          threadId={threadId}
          workerThreadId={workerThreadId}
          restore={restore}
          onClose={() => setOpen(false)}
          onChanged={onChanged}
        />
      ) : null}
    </div>
  );
}
