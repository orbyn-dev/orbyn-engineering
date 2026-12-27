import { Archive, RefreshCw } from "lucide-react";
import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import type { Thread } from "../../../api/types";
import type { PullChangeBreakdown } from "../../../generated/PullChangeBreakdown";
import { compactAge } from "../../../lib/format";
import { useWaited } from "../../../lib/motion";
import { useAsync, toFailure } from "../../../lib/useAsync";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { pullChanged } from "../model/pullTopics";
import { pullsIn, threadApi } from "../api";
import { repoPart, usePullRepo } from "./pullRepo";

type Kind = "added" | "modified" | "deleted" | "renamed";
const KINDS: { kind: Kind; label: string }[] = [
  { kind: "added", label: "Added" },
  { kind: "modified", label: "Modified" },
  { kind: "deleted", label: "Deleted" },
  { kind: "renamed", label: "Renamed" },
];

const finiteCount = (value: unknown): number => {
  const n = Number(value);
  return Number.isFinite(n) ? n : 0;
};

/** The bar's segments: each kind that has files, sized by its share of the four kinds. None when no file has a kind. */
export function breakdownBars(counts: PullChangeBreakdown): { kind: Kind; share: number }[] {
  const total = KINDS.reduce((sum, { kind }) => sum + finiteCount(counts[kind]), 0);
  if (total === 0) return [];
  return KINDS.filter(({ kind }) => finiteCount(counts[kind]) > 0).map(({ kind }) => ({ kind, share: (finiteCount(counts[kind]) / total) * 100 }));
}

function Skeleton({ label }: { label: string }) {
  return (
    <div className="pull-linked-skel" aria-busy="true" aria-label={label}>
      <span /> <span />
    </div>
  );
}

function Failed({ text, detail, onRetry }: { text: string; detail?: string; onRetry(): void }) {
  return (
    <div className="pull-linked-failed" role="alert">
      <span className="muted">{text}{detail ? ` ${detail}` : ""}</span>
      <Button small icon={<RefreshCw size={13} aria-hidden />} onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}

/** The files by kind and the lines, as a bar with the numbers under it: never colour alone. */
export function ChangeBreakdownCard({ projectId, number, showLines = true }: { projectId: string; number: number; showLines?: boolean }) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const read = useAsync(`pull-breakdown:${projectId}${repoPart(repoId)}:${number}`, (signal) => api.breakdown(projectId, number, signal), { keep: true, refreshOn: pullChanged(projectId, number) });
  const waited = useWaited(read.status === "loading");
  const data = read.data;
  return (
    <div className="pull-card pull-breakdown">
      <b>Change breakdown</b>
      {read.status === "error" && !data ? (
        <Failed text="Can’t load the breakdown." detail={toFailure(read.error).message} onRetry={read.reload} />
      ) : data === null ? (
        waited ? <Skeleton label="Loading the breakdown" /> : null
      ) : (
        <>
          <div className="pull-bar" aria-hidden>
            {breakdownBars(data).map((bar) => (
              <i key={bar.kind} data-kind={bar.kind} style={{ width: `${bar.share}%` }} />
            ))}
          </div>
          <div className="pull-breakdown-kinds">
            {KINDS.map(({ kind, label }) => (
              <div key={kind}>
                <b>{finiteCount(data[kind])}</b>
                <span data-kind={kind}>{label}</span>
              </div>
            ))}
          </div>
          {(() => {
            const rawFiles = Number(data.files);
            const totalFiles = Number.isFinite(rawFiles) ? rawFiles : KINDS.reduce((sum, { kind }) => sum + finiteCount(data[kind]), 0);
            return (
              <div className="pull-kv">
                <span>{totalFiles} {totalFiles === 1 ? "file" : "files"}</span>
                {showLines ? (
                  <b>
                    <span className="pull-num">
                      +{finiteCount(data.additions)} <span className="pull-num-del">−{finiteCount(data.deletions)}</span>
                    </span>{" "}
                    lines
                  </b>
                ) : null}
              </div>
            );
          })()}
        </>
      )}
    </div>
  );
}

/** Where a linked thread stands: working, waiting for the person, failed, or how long since it moved. */
function stand(thread: Thread): { word: string; tone: "run" | "warn" | "fail" | "age" } {
  const state = thread.active_run?.state ?? thread.last_run_state;
  if (state === "running" || state === "starting" || state === "admitted") return { word: runStateLabels[state], tone: "run" };
  if (state === "awaiting_approval") return { word: runStateLabels[state], tone: "warn" };
  if (state === "failed") return { word: runStateLabels[state], tone: "fail" };
  return { word: compactAge(thread.updated_at), tone: "age" };
}

/** Reads the threads linked to this pull request; shared by the side column and LinkedThreadsCard. */
export function useLinkedThreads(projectId: string, number: number) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  return useAsync(
    `pull-linked-threads:${projectId}${repoPart(repoId)}:${number}`,
    (signal) => api.linkedThreads(projectId, number, signal),
    { keep: true, refreshOn: pullChanged(projectId, number) },
  );
}

/** Every thread the service links to this pull request; a row opens the thread. Titles are the people's text. */
export function LinkedThreadsCard({
  projectId,
  number,
  shared,
}: {
  projectId: string;
  number: number;
  shared?: ReturnType<typeof useLinkedThreads>;
}) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const pullKey = `pull-linked-threads:${projectId}${repoPart(repoId)}:${number}`;
  const own = useAsync(
    pullKey,
    (signal) => api.linkedThreads(projectId, number, signal),
    { enabled: !shared, keep: true, refreshOn: pullChanged(projectId, number) },
  );
  const read = shared ?? own;
  const engines = useWorkspace((state) => state.engines.data);
  const pushToast = useUi((state) => state.pushToast);
  const [archiving, setArchiving] = useState<string | null>(null);
  const rowRefs = useRef(new Map<string, HTMLDivElement>());
  const headingRef = useRef<HTMLElement>(null);
  const activeKeyRef = useRef(pullKey);
  activeKeyRef.current = pullKey;
  const pendingArchiveRef = useRef<{ removedId: string; fallbackId: string | null } | null>(null);
  const waited = useWaited(read.status === "loading");
  const data = read.data;
  const visible = data === null ? null : data.filter((entry) => !entry.lifecycle?.archived_at);
  useLayoutEffect(() => { pendingArchiveRef.current = null; }, [pullKey]);
  useLayoutEffect(() => {
    const pending = pendingArchiveRef.current;
    if (!pending || visible?.some((entry) => entry.id === pending.removedId)) return;
    pendingArchiveRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    const fallbackRow = pending.fallbackId ? rowRefs.current.get(pending.fallbackId) : undefined;
    const target =
      fallbackRow?.querySelector<HTMLElement>('button[aria-label^="Archive thread"]:not(:disabled)') ??
      fallbackRow?.querySelector<HTMLElement>('[role="link"], button:not(:disabled)') ??
      headingRef.current;
    target?.focus({ preventScroll: true });
  }, [visible]);
  const open = (thread: Thread) => navigate({ name: "thread", id: thread.id });
  const key = (event: KeyboardEvent, thread: Thread) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    open(thread);
  };
  const archive = async (thread: Thread, index: number) => {
    const requestKey = pullKey;
    const active = document.activeElement;
    const row = rowRefs.current.get(thread.id);
    const hadFocus = !active || active === document.body || active === document.documentElement || Boolean(row?.contains(active));
    const fallbackId = visible?.[index + 1]?.id ?? visible?.[index - 1]?.id ?? null;
    setArchiving(thread.id);
    try {
      const next = await threadApi.patchThread(thread.id, { archived: true });
      useWorkspace.getState().putThread(next);
      if (hadFocus && activeKeyRef.current === requestKey) pendingArchiveRef.current = { removedId: thread.id, fallbackId };
      read.setData((data ?? []).filter((entry) => entry.id !== thread.id));
      pushToast("Thread archived", "done", {
        label: "Undo",
        run: () => {
          void threadApi.patchThread(thread.id, { archived: false }).then(
            (restored) => {
              useWorkspace.getState().putThread(restored);
              read.reload();
            },
            (failure: unknown) => pushToast(`Couldn't undo. ${toFailure(failure).message}`),
          );
        },
      });
    } catch (failure) {
      pushToast(`Couldn't archive the thread. ${toFailure(failure).message}`);
    } finally {
      setArchiving(null);
    }
  };
  const title = visible && visible.length > 0 ? `Linked threads · ${visible.length}` : "Linked threads";
  return (
    <div className="pull-card pull-linked">
      <b ref={headingRef} tabIndex={-1}>{title}</b>
      {read.status === "error" && !visible ? (
        <Failed text="Can’t load the linked threads. Nothing is changed." onRetry={read.reload} />
      ) : visible === null ? (
        <div className="pull-linked-skel" aria-busy="true" aria-label={waited ? "Loading linked threads" : undefined}>
          {waited && <span />}
        </div>
      ) : visible.length === 0 ? (
        <span className="muted">No thread is linked to this pull request.</span>
      ) : (
        visible.map((thread, index) => {
          const where = stand(thread);
          const engine = engines?.find((entry) => entry.id === thread.engine)?.name ?? thread.engine;
          const busy = thread.active_run !== null || archiving === thread.id;
          return (
            <div
              key={thread.id}
              ref={(node) => {
                if (node) rowRefs.current.set(thread.id, node);
                else rowRefs.current.delete(thread.id);
              }}
              className="pull-linked-item"
            >
              <div className="pull-linked-row" role="link" tabIndex={0} onClick={() => open(thread)} onKeyDown={(event) => key(event, thread)}>
                <span className="pull-linked-top">
                  <b>{thread.title}</b>
                  <span className="pull-linked-state" data-tone={where.tone}>{where.word}</span>
                </span>
                <span className="muted">
                  {engine}
                  {thread.worktree?.branch ? <> {"·"} <span className="pull-mono">{thread.worktree.branch}</span></> : null}
                </span>
              </div>
              <IconButton label={`Archive thread: ${thread.title}`} title="Archive thread" disabled={busy} onClick={() => void archive(thread, index)}>
                <Archive size={13} aria-hidden />
              </IconButton>
            </div>
          );
        })
      )}
    </div>
  );
}
