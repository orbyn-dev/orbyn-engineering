import { Archive, GitFork, Loader2 } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "./api";
import type { Thread } from "../../api/types";
import { useNow } from "../../lib/useNow";
import { toFailure } from "../../lib/useAsync";
import { navigate } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { Button } from "../../ui/controls";
import { unarchiveThread } from "../workspace";
import { usageShare } from "./composer/view/ComposerExtras";
import { useCompacting } from "./useCompacting";
import { useThreadLogs } from "../../product/state/threadLogs";
import { waitLeft } from "../../lib/format";

const tokens = (count: number) => (count >= 1000 ? `${Math.round(count / 1000)}k` : String(count));

/** The compact step: a spinner and how large the thread is now. */
export function CompactingStep({ thread }: { thread: Thread }) {
  const compacting = useCompacting(thread);
  const usage = useThreadLogs((state) => state.logs[thread.id]?.usage);
  const share = usageShare(usage);
  if (!compacting) return null;
  return (
    <div className="compacting" role="status">
      <p className="compacting-step">
        <Loader2 size={14} className="spin" aria-hidden />
        {share ? `Compacting · ${tokens(share.used)} tokens` : "Compacting"}
      </p>
    </div>
  );
}

/** An archived thread is read-only: unarchive it, or fork from its end. */
export function ArchivedBanner({ thread }: { thread: Thread }) {
  const pushToast = useUi((state) => state.pushToast);
  const putThread = useWorkspace((state) => state.putThread);
  const lastRun = useThreadLogs((state) => state.logs[thread.id]?.items.findLast((item) => item.runId !== null)?.runId ?? null);
  const [forking, setForking] = useState(false);
  const forkingRef = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const fork = async () => {
    if (!lastRun || forkingRef.current) return;
    forkingRef.current = true;
    setForking(true);
    try {
      const child = await api.forkThread(thread.id, lastRun);
      putThread(child);
      navigate({ name: "thread", id: child.id });
    } catch (failure) {
      pushToast(`Couldn't fork. ${toFailure(failure).message}`);
    } finally {
      forkingRef.current = false;
      if (mounted.current) setForking(false);
    }
  };
  return (
    <div className="archived-banner">
      <span className="archived-text" role="status">
        <Archive size={16} aria-hidden />
        This thread is archived and read-only.
      </span>
      <span className="archived-actions">
        {lastRun && thread.lifecycle?.relation !== "side_chat" ? (
          <Button small tone="quiet" busy={forking} icon={<GitFork size={14} aria-hidden />} onClick={() => void fork()}>
            Fork to new thread
          </Button>
        ) : null}
        <Button small tone="primary" disabled={thread.project_removed === true} onClick={() => void unarchiveThread(thread)}>
          Unarchive
        </Button>
      </span>
    </div>
  );
}

const day = (iso: string) => new Date(iso).toLocaleDateString("en-GB", { day: "numeric", month: "short" });

/** What the header says about the thread while it is archived, compacting or waiting out a limit; null when none applies. */
export function useThreadChip(thread: Thread): ReactNode {
  const compacting = useCompacting(thread);
  const limit = thread.lifecycle?.limit;
  const resetsAt = limit?.resets_at ? Date.parse(limit.resets_at) : Number.NaN;
  const now = useNow(!Number.isNaN(resetsAt) && Date.now() < resetsAt + 1000);
  const archivedAt = thread.lifecycle?.archived_at;
  if (archivedAt) {
    return (
      <span className="page-sub-item">
        <Archive size={13} aria-hidden />
        Archived {day(archivedAt)}
      </span>
    );
  }
  if (compacting) {
    return (
      <span className="page-sub-item">
        <Loader2 size={13} className="spin" aria-hidden />
        Compacting
      </span>
    );
  }
  if (limit && !thread.active_run && resetsAt > now) {
    return <span className="page-sub-item limit-label">Waiting · {waitLeft(resetsAt - now)}</span>;
  }
  return null;
}
