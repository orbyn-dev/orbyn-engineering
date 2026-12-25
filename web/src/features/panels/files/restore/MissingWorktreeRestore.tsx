import { Lock } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { FileTarget } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { isAbortError, toFailure } from "../../../../lib/useAsync";
import { Button } from "../../../../ui/controls";
import { useExplorer } from "../../../workspace";
import {
  canSendPersonKey,
  previewThreadWorktreeRestore,
  restoreThreadWorktree,
  type ApiFailure,
  type ThreadRestorePreview,
} from "../../api";
import "./missingWorktreeRestore.css";

type WorktreeTarget = Extract<FileTarget, { kind: "worktree" }>;

type RestoreState =
  | { kind: "loading" }
  | { kind: "preview"; preview: ThreadRestorePreview }
  | { kind: "restoring"; preview: ThreadRestorePreview }
  | { kind: "error"; phase: "preview" | "restore"; failure: ApiFailure }
  | { kind: "restored"; restored: ThreadRestorePreview };

function shortRevision(revision: string): string {
  return revision.length > 10 ? revision.slice(0, 7) : revision;
}

async function refreshExplorerAfterRestore(projectId: string, targetProjectId: string, threadId: string | null) {
  const explorer = useExplorer.getState();
  const loads = { thread: threadId, refresh: true, afterRestore: true };
  const projects = projectId === targetProjectId ? [projectId] : [projectId, targetProjectId];
  await Promise.all(
    projects.map((id) =>
      explorer.worktrees[id]
        ? explorer.reload(id, loads)
        : explorer.loadWorktrees(id, loads),
    ),
  );
}

/**
 * Distinguishes an available checkout from a missing one eligible for managed recovery.
 * Only threads bound to a managed Git worktree can call `/api/threads/{id}/worktree/restore`.
 */
function useRestoreTarget(target: WorktreeTarget, threadId: string | null) {
  const thread = useWorkspace((state) => (threadId ? state.threads[threadId] : undefined));
  const worktree = useExplorer((state) =>
    state.worktrees[target.projectId]?.data?.worktrees.find((one) => one.id === target.worktreeId),
  );
  if (worktree && worktree.read_only_reason !== "missing") return { available: worktree };
  if (!threadId || !worktree) return null;
  if (thread && thread.worktree === null) return null;
  const ownedByThread =
    worktree.threads.some((one) => one.id === threadId) ||
    (thread?.worktree?.path !== undefined && thread.worktree.path === worktree.path);
  if (!ownedByThread) return null;
  return { threadId };
}

/** A worktree whose folder is gone: shows an explicit restore preview for managed thread worktrees, or a refresh fallback otherwise. */
export function MissingWorktree({ target, threadId }: { target: WorktreeTarget; threadId: string | null }) {
  const recovery = useRestoreTarget(target, threadId);
  // Explorer retains the last row through pending and failed reads. It cannot
  // establish that a checkout is still missing (or ready) until a read succeeds.
  const list = useExplorer((store) => store.worktrees[target.projectId]);
  const stale = list?.loading || list?.error;
  const restoreThreadId = stale ? undefined : recovery?.threadId;
  const [state, setState] = useState<RestoreState>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  const mountedRef = useRef(true);
  const focusPreviewOnLoadRef = useRef(false);
  const previewCardRef = useRef<HTMLElement>(null);
  const restoreButtonRef = useRef<HTMLButtonElement>(null);
  const retryButtonRef = useRef<HTMLButtonElement>(null);
  const restoredCardRef = useRef<HTMLDivElement>(null);
  const personAllowed = canSendPersonKey();

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refreshWorktrees = useCallback(() => {
    return useExplorer.getState().loadWorktrees(target.projectId, { thread: threadId, refresh: true });
  }, [target.projectId, threadId]);

  // A list read may finish while confirmation is in flight. Only an explicit
  // retry can start a new preview after a refused write.
  const previewThreadId = state.kind === "restoring" || (state.kind === "error" && state.phase === "restore")
    ? undefined : restoreThreadId;
  useEffect(() => {
    if (!previewThreadId) {
      setState((current) => current.kind === "preview" ? { kind: "loading" } : current);
      return;
    }
    const controller = new AbortController();
    setState({ kind: "loading" });
    previewThreadWorktreeRestore(previewThreadId, controller.signal)
      .then((preview) => {
        if (controller.signal.aborted) return;
        setState({ kind: "preview", preview });
      })
      .catch((error: unknown) => {
        if (controller.signal.aborted || isAbortError(error)) return;
        setState({ kind: "error", phase: "preview", failure: toFailure(error) });
      });
    return () => controller.abort();
  }, [previewThreadId, attempt]);

  useEffect(() => {
    if (document.activeElement !== document.body) {
      focusPreviewOnLoadRef.current = false;
      return;
    }
    if (state.kind === "preview" && focusPreviewOnLoadRef.current) {
      focusPreviewOnLoadRef.current = false;
      (restoreButtonRef.current ?? previewCardRef.current)?.focus();
    } else if (state.kind === "error") {
      retryButtonRef.current?.focus();
    } else if (state.kind === "restored") {
      restoredCardRef.current?.focus();
    }
  }, [state.kind]);

  const handleRefresh = useCallback(() => {
    focusPreviewOnLoadRef.current = true;
    setState({ kind: "loading" });
    void refreshWorktrees();
  }, [refreshWorktrees]);

  const handleRetry = useCallback(() => {
    focusPreviewOnLoadRef.current = true;
    setState({ kind: "loading" });
    setAttempt((count) => count + 1);
  }, []);

  const handleConfirmRestore = useCallback(async () => {
    if (!restoreThreadId || state.kind !== "preview") return;
    const confirmedPreview = state.preview;
    setState({ kind: "restoring", preview: confirmedPreview });
    try {
      const restored = await restoreThreadWorktree(restoreThreadId, confirmedPreview);
      void refreshExplorerAfterRestore(restored.project_id, target.projectId, threadId);
      if (!mountedRef.current) return;
      setState({ kind: "restored", restored });
    } catch (error: unknown) {
      if (!mountedRef.current || isAbortError(error)) return;
      setState({ kind: "error", phase: "restore", failure: toFailure(error) });
    }
  }, [restoreThreadId, state, target.projectId, threadId]);

  if (stale && state.kind !== "restoring" && state.kind !== "restored") {
    return list?.error
      ? <ErrorState title="Couldn’t refresh Explorer" failure={list.error} onRetry={handleRefresh} />
      : <Loading label="Refreshing Explorer" rows={4} />;
  }

  // Worktree tabs survive a restore. On return, show the current Explorer row
  // instead of requesting another preview for a folder that now exists.
  if (recovery?.available && state.kind !== "restored" && state.kind !== "restoring") {
    return (
      <div className="explorer-file">
        <Empty title="Explorer ready">
          <p className="wt-restore-mono">{recovery.available.path}</p>
          <Button small tone="quiet" onClick={refreshWorktrees}>
            Refresh explorer
          </Button>
        </Empty>
      </div>
    );
  }

  if (!restoreThreadId && state.kind !== "restored" && state.kind !== "restoring") {
    return (
      <div className="explorer-file">
        <div className="x2banner" role="status">
          <Lock size={14} aria-hidden />
          <span>This worktree is missing from disk.</span>
        </div>
        <Empty title="Nothing to browse">
          <p className="t3">Its folder was moved or deleted. Restore the folder and refresh, or remove the worktree from the list.</p>
          <Button small tone="quiet" onClick={refreshWorktrees}>
            Refresh
          </Button>
        </Empty>
      </div>
    );
  }

  return (
    <div className="explorer-file">
      {state.kind === "restored" ? null : (
        <div className="x2banner" role="status">
          <Lock size={14} aria-hidden />
          <span>This worktree is missing from disk.</span>
        </div>
      )}
      {state.kind === "loading" ? (
        <Loading label="Checking restore preview" rows={4} />
      ) : (
        <div className="wt-restore">
          {state.kind === "preview" || state.kind === "restoring" ? (
            <section
              ref={previewCardRef}
              className="wt-restore-card wt-restore-card-warn"
              aria-label="Missing managed worktree"
              tabIndex={-1}
              data-worktree-state="missing"
              data-restore-preview="true"
            >
              <div className="wt-restore-head">
                <h2 className="wt-restore-title">Managed worktree missing</h2>
                <span className="wt-restore-pill wt-restore-pill-warn">Restore preview</span>
              </div>
              <p className="wt-restore-muted">
                The managed worktree directory is missing on disk. Review the restore preview before recreating it.
              </p>
              <div className="wt-restore-kv">
                <div className="wt-restore-kv-item">
                  <span className="wt-restore-kv-label">Branch tip</span>
                  <code className="wt-restore-mono" title={state.preview.revision}>
                    {state.preview.branch} · {shortRevision(state.preview.revision)}
                  </code>
                </div>
                <div className="wt-restore-kv-item">
                  <span className="wt-restore-kv-label">Destination path</span>
                  <code className="wt-restore-mono" title={state.preview.path}>
                    {state.preview.path}
                  </code>
                </div>
              </div>
              <p className="wt-restore-note">
                <strong>Uncommitted work:</strong> {state.preview.warning}
              </p>
              <div className="wt-restore-actions">
                {personAllowed ? (
                  <Button
                    ref={restoreButtonRef}
                    tone="primary"
                    small
                    busy={state.kind === "restoring"}
                    disabled={state.kind === "restoring"}
                    onClick={() => void handleConfirmRestore()}
                    data-restore-action="confirm"
                  >
                    Restore worktree
                  </Button>
                ) : (
                  <span className="wt-restore-muted">Open the desktop app to restore this worktree.</span>
                )}
                <Button
                  tone="quiet"
                  small
                  disabled={state.kind === "restoring"}
                  onClick={handleRefresh}
                >
                  Refresh
                </Button>
              </div>
            </section>
          ) : null}

          {state.kind === "error" ? (
            <div
              className="wt-restore-card wt-restore-card-error"
              role="alert"
              data-worktree-state="error"
            >
              <div className="wt-restore-head">
                <h2 className="wt-restore-title">
                  {state.phase === "restore" ? "Couldn’t restore worktree" : "Couldn’t load restore preview"}
                </h2>
                <span className="wt-restore-pill wt-restore-pill-error">Retry needed</span>
              </div>
              <p className="wt-restore-muted">{state.failure.message}</p>
              <div className="wt-restore-actions">
                <Button
                  ref={retryButtonRef}
                  tone="primary"
                  small
                  onClick={handleRetry}
                  data-restore-action="retry"
                >
                  Retry
                </Button>
                <Button tone="quiet" small onClick={handleRefresh}>
                  Refresh
                </Button>
              </div>
            </div>
          ) : null}

          {state.kind === "restored" ? (
            <div
              ref={restoredCardRef}
              className="wt-restore-card wt-restore-card-ready"
              role="status"
              tabIndex={-1}
              data-worktree-state="restored"
            >
              <div className="wt-restore-head">
                <h2 className="wt-restore-title">Worktree restored</h2>
                {!stale && recovery?.available && <span className="wt-restore-pill wt-restore-pill-ready">Explorer ready</span>}
              </div>
              <p className="wt-restore-muted">
                Recreated <code className="wt-restore-mono">{state.restored.path}</code> at{" "}
                <code className="wt-restore-mono" title={state.restored.revision}>
                  {state.restored.branch} · {shortRevision(state.restored.revision)}
                </code>
                .
              </p>
              {list?.error && <ErrorState compact title="Couldn’t refresh Explorer" failure={list.error} />}
              <div className="wt-restore-actions">
                <Button
                  tone="quiet"
                  small
                  busy={list?.loading}
                  onClick={() => void refreshExplorerAfterRestore(state.restored.project_id, target.projectId, threadId)}
                >
                  Refresh explorer
                </Button>
              </div>
            </div>
          ) : null}
        </div>
      )}
    </div>
  );
}
