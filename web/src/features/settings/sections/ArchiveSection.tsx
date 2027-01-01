import { Archive } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { NativeButton, StatusPill } from "../../../ui/native";
import { Empty, Loading } from "../../../product/ui/states";
import { ConfirmDialog } from "../../../ui/Dialog";

interface ArchiveGroup {
  key: string;
  name: string;
  removed: boolean;
  owned: Thread[];
}

interface ArchiveIdentity {
  title: string;
  projectLabel: string;
  timestamp: string;
  detail: string | null;
  deleteLabel: string;
  duplicateTitle: boolean;
}

function minuteBucket(iso: string): string {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? iso : String(Math.floor(at.getTime() / 60_000));
}

function formatArchiveTimestamp(iso: string, includeSeconds: boolean): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const datePart = at.toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" });
  const timePart = at.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    ...(includeSeconds ? { second: "2-digit" } : {}),
  });
  return `${datePart}, ${timePart}`;
}

function folderHint(cwd: string): string {
  const trimmed = cwd.trim().replace(/[\\/]+$/, "");
  if (!trimmed || trimmed === "/") return "";
  const parts = trimmed.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? trimmed;
}

function distinctDetails(colliding: Thread[]): Map<string, string> {
  const out = new Map<string, string>();
  const useFullCwd = new Set(colliding.map((t) => t.cwd.trim())).size > new Set(colliding.map((t) => folderHint(t.cwd))).size;
  const extractors: ((thread: Thread) => string)[] = [
    (thread) => (thread.worktree?.branch?.trim() ? `Branch ${thread.worktree.branch.trim()}` : ""),
    (thread) => {
      const folder = useFullCwd ? thread.cwd.trim() : folderHint(thread.cwd);
      return folder ? `Folder ${folder}` : "";
    },
    (thread) => (thread.created_at && thread.created_at !== thread.updated_at ? `Created ${formatArchiveTimestamp(thread.created_at, true)}` : ""),
    (thread) => thread.model?.trim() || thread.engine.trim(),
    (thread) => (thread.source === "orbyn-transcript" ? "Imported transcript" : "Session"),
  ];
  const activeExtractors = extractors.filter((read) => new Set(colliding.map(read)).size > 1);
  const provisional = colliding.map((thread) => {
    const parts: string[] = [];
    for (const read of activeExtractors) {
      const value = read(thread);
      if (value && !parts.includes(value)) parts.push(value);
      if (parts.length >= 2) break;
    }
    return { thread, base: parts.join(" · ") };
  });
  const baseCounts = new Map<string, number>();
  for (const item of provisional) baseCounts.set(item.base, (baseCounts.get(item.base) ?? 0) + 1);
  const seen = new Map<string, number>();
  for (const item of provisional) {
    if ((baseCounts.get(item.base) ?? 0) <= 1 && item.base) {
      out.set(item.thread.id, item.base);
      continue;
    }
    const index = (seen.get(item.base) ?? 0) + 1;
    seen.set(item.base, index);
    out.set(item.thread.id, item.base ? `${item.base} · Entry ${index}` : `Entry ${index}`);
  }
  return out;
}

function buildArchiveIdentities(groups: ArchiveGroup[]): Map<string, ArchiveIdentity> {
  const rows = groups.flatMap((group) => group.owned.map((thread) => ({ group, thread })));
  const titleCounts = new Map<string, number>();
  const groupMinuteCounts = new Map<string, number>();
  const titleMinuteCounts = new Map<string, number>();

  for (const { group, thread } of rows) {
    const title = thread.title.trim() || "Untitled chat";
    const bucket = minuteBucket(thread.updated_at);
    titleCounts.set(title, (titleCounts.get(title) ?? 0) + 1);
    groupMinuteCounts.set(`${group.key}:${bucket}`, (groupMinuteCounts.get(`${group.key}:${bucket}`) ?? 0) + 1);
    titleMinuteCounts.set(`${title}:${bucket}`, (titleMinuteCounts.get(`${title}:${bucket}`) ?? 0) + 1);
  }

  const timestamps = new Map<string, string>();
  const collisionBuckets = new Map<string, Thread[]>();
  for (const { group, thread } of rows) {
    const title = thread.title.trim() || "Untitled chat";
    const bucket = minuteBucket(thread.updated_at);
    const includeSeconds = (groupMinuteCounts.get(`${group.key}:${bucket}`) ?? 0) > 1
      || (titleMinuteCounts.get(`${title}:${bucket}`) ?? 0) > 1;
    const timestamp = formatArchiveTimestamp(thread.updated_at, includeSeconds);
    timestamps.set(thread.id, timestamp);
    const collisionKey = `${group.name}\0${group.removed ? "1" : "0"}\0${title}\0${timestamp}`;
    const list = collisionBuckets.get(collisionKey) ?? [];
    list.push(thread);
    collisionBuckets.set(collisionKey, list);
  }

  const details = new Map<string, string>();
  for (const colliding of collisionBuckets.values()) {
    if (colliding.length < 2) continue;
    for (const [id, detail] of distinctDetails(colliding)) {
      details.set(id, detail);
    }
  }

  const identities = new Map<string, ArchiveIdentity>();
  for (const { group, thread } of rows) {
    const title = thread.title.trim() || "Untitled chat";
    const projectLabel = group.removed && group.name !== "Removed project"
      ? `${group.name} (Removed)`
      : group.name;
    const timestamp = timestamps.get(thread.id) ?? thread.updated_at;
    const detail = details.get(thread.id) ?? null;
    const duplicateTitle = (titleCounts.get(title) ?? 0) > 1;
    const deleteLabel = duplicateTitle
      ? `Delete ${title}, ${projectLabel}, ${timestamp}${detail ? `, ${detail}` : ""}`
      : `Delete ${title}`;
    identities.set(thread.id, { title, projectLabel, timestamp, detail, deleteLabel, duplicateTitle });
  }
  return identities;
}

/** The project's name over its archived threads. A project that was removed keeps its group, with a neutral Removed tag. */
export function ArchiveGroupHead({ name, removed }: { name: string; removed: boolean }) {
  return <p className="set-grp set-grp-tight">{name}{removed ? <StatusPill tone="idle" label="Removed" /> : null}</p>;
}

function ArchiveRow({ thread, removed, identity, restoring, setActionRef, onRestore, onRequestDelete }: {
  thread: Thread;
  removed: boolean;
  identity: ArchiveIdentity;
  restoring: string | null;
  setActionRef: (id: string, el: HTMLButtonElement | null) => void;
  onRestore: (thread: Thread, trigger: HTMLButtonElement) => void;
  onRequestDelete: (thread: Thread) => void;
}) {
  const metaId = useId();
  const detailId = useId();
  const rowDescribedBy = identity.detail ? `${metaId} ${detailId}` : metaId;
  return (
    <div role="row" className="set-tr">
      <span role="cell" className="archive-chat-cell">
        <span>{identity.title}</span>
        {identity.detail ? <span id={detailId} className="sub">{identity.detail}</span> : null}
      </span>
      <span role="cell" id={metaId} className="t3 archive-chat-time">{identity.timestamp}</span>
      <span role="cell" className="row-actions">
        {removed ? (
          <span title="Add the project back to unarchive">
            <NativeButton size="sm" disabled aria-label={`Unarchive ${identity.title}`}>Unarchive</NativeButton>
          </span>
        ) : (
          <NativeButton
            ref={(el) => setActionRef(thread.id, el)}
            size="sm"
            disabled={!!restoring}
            busy={restoring === thread.id}
            aria-label={`Unarchive ${identity.title}`}
            aria-describedby={rowDescribedBy}
            onClick={(event) => onRestore(thread, event.currentTarget)}
          >
            Unarchive
          </NativeButton>
        )}
        <NativeButton
          ref={removed ? (el) => setActionRef(thread.id, el) : undefined}
          size="sm"
          variant="danger"
          disabled={restoring === thread.id}
          aria-label={identity.deleteLabel}
          aria-describedby={identity.duplicateTitle ? undefined : metaId}
          onClick={() => onRequestDelete(thread)}
        >
          Delete
        </NativeButton>
      </span>
    </div>
  );
}

export function ArchiveSection() {
  const projects = useVisibleProjects();
  const allProjects = useWorkspace((state) => state.projects.data);
  const [threads, setThreads] = useState<Thread[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [restoring, setRestoring] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Thread | null>(null);
  const [reload, setReload] = useState(0);
  const rowActionRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const emptyActionRef = useRef<HTMLButtonElement>(null);
  const pendingRowFocus = useRef<{ id: string; index: number } | null>(null);
  useEffect(() => {
    const abort = new AbortController();
    api.archivedThreads(abort.signal).then(
      (list) => {
        if (abort.signal.aborted) return;
        setThreads(list.sort((a, b) => b.updated_at.localeCompare(a.updated_at)));
        setError(null);
      },
      (failure: unknown) => {
        if (!abort.signal.aborted) setError(toFailure(failure).message);
      },
    );
    return () => abort.abort();
  }, [reload]);
  const remove = async (thread: Thread) => {
    const index = orderedThreadIds.indexOf(thread.id);
    if (index >= 0) pendingRowFocus.current = { id: thread.id, index };
    try {
      await api.deleteThread(thread.id);
      setThreads(current => current?.filter(entry => entry.id !== thread.id) ?? null);
    } catch (failure) {
      if (pendingRowFocus.current?.id === thread.id) pendingRowFocus.current = null;
      throw failure;
    }
  };
  const restore = async (thread: Thread, trigger: HTMLButtonElement) => {
    if (restoring || thread.project_removed) return;
    const index = orderedThreadIds.indexOf(thread.id);
    if (index >= 0 && trigger.contains(document.activeElement)) {
      pendingRowFocus.current = { id: thread.id, index };
    }
    setRestoring(thread.id);
    setError(null);
    try {
      const restored = await api.patchThread(thread.id, { archived: false });
      useWorkspace.getState().putThread(restored);
      setThreads(current => current?.filter(entry => entry.id !== thread.id) ?? null);
    } catch (failure) {
      if (pendingRowFocus.current?.id === thread.id) pendingRowFocus.current = null;
      setError(toFailure(failure).message);
    } finally {
      setRestoring(null);
    }
  };
  // The sidebar's order first, then archived threads from projects the lists leave out, then removed projects.
  const visibleIds = new Set(projects?.map((project) => project.id) ?? []);
  const nameOf = (id: string, owned: Thread[]) => {
    const known = projects?.find((project) => project.id === id)?.name
      ?? allProjects?.find((project) => project.id === id)?.name
      ?? owned.find((thread) => thread.removed_project_name?.trim())?.removed_project_name?.trim();
    if (known?.trim()) return known.trim();
    return owned.every((thread) => thread.scratch) ? "No project" : "Unknown project";
  };
  const groups: ArchiveGroup[] = threads === null || !projects ? [] : [
    ...projects.map((project) => ({ key: project.id, name: project.name, removed: false, owned: threads.filter((thread) => !thread.project_removed && thread.project_id === project.id) })),
    ...[...new Set(threads.filter((thread) => !thread.project_removed && !visibleIds.has(thread.project_id)).map((thread) => thread.project_id))].map((id) => {
      const owned = threads.filter((thread) => !thread.project_removed && thread.project_id === id);
      return {
        key: id,
        name: nameOf(id, owned),
        removed: false,
        owned,
      };
    }),
    ...[...new Set(threads.filter((thread) => thread.project_removed).map((thread) => thread.project_id))].map((id) => {
      const owned = threads.filter((thread) => thread.project_removed && thread.project_id === id);
      const removedName = owned.find((thread) => thread.removed_project_name?.trim())?.removed_project_name?.trim();
      return { key: id, name: removedName || "Removed project", removed: true, owned };
    }),
  ].filter((group) => group.owned.length > 0);
  const identities = buildArchiveIdentities(groups);
  const orderedThreadIds = groups.flatMap((group) => group.owned.map((thread) => thread.id));
  const setActionRef = (id: string, el: HTMLButtonElement | null) => {
    if (el) rowActionRefs.current.set(id, el);
    else rowActionRefs.current.delete(id);
  };
  const deletingIdentity = deleting ? identities.get(deleting.id) ?? null : null;
  useLayoutEffect(() => {
    const pending = pendingRowFocus.current;
    if (!pending || restoring !== null || deleting !== null || orderedThreadIds.includes(pending.id)) return;
    pendingRowFocus.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    const nextId = orderedThreadIds[Math.min(pending.index, orderedThreadIds.length - 1)];
    if (nextId) rowActionRefs.current.get(nextId)?.focus({ preventScroll: true });
    else emptyActionRef.current?.focus({ preventScroll: true });
  }, [orderedThreadIds, restoring, deleting]);
  return (
    <>
      {error ? (
        <p className="field-error" role="alert">
          {error}
          {threads === null ? (
            <NativeButton size="sm" onClick={() => { setError(null); setReload((count) => count + 1); }}>Retry</NativeButton>
          ) : null}
        </p>
      ) : null}
      {error && threads === null ? null : !threads || !projects ? (
        <Loading label="Loading archived chats" rows={3} />
      ) : groups.length === 0 ? (
        <div className="archive-empty">
          <Archive size={20} strokeWidth={1.5} aria-hidden />
          <Empty title="No archived chats">
            <NativeButton ref={emptyActionRef} variant="primary" size="sm" onClick={() => navigate({ name: "home" })}>
              Back to chats
            </NativeButton>
          </Empty>
        </div>
      ) : (
        <>
          {groups.map((group) => (
              <section key={group.key} aria-label={group.name}>
                <ArchiveGroupHead name={group.name} removed={group.removed} />
                <div className="set-tbl-scroll">
                  <div className="set-tbl set-archive-tbl" role="table" aria-label={`Archived chats in ${group.name}`}>
                    {group.owned.map((thread) => {
                      const identity = identities.get(thread.id);
                      if (!identity) return null;
                      return (
                        <ArchiveRow
                          key={thread.id}
                          thread={thread}
                          removed={group.removed}
                          identity={identity}
                          restoring={restoring}
                          setActionRef={setActionRef}
                          onRestore={(entry, trigger) => void restore(entry, trigger)}
                          onRequestDelete={setDeleting}
                        />
                      );
                    })}
                  </div>
                </div>
              </section>
          ))}
          {deleting && deletingIdentity ? (
            <ConfirmDialog
              title={`Delete “${deletingIdentity.title}”?`}
              confirmLabel="Delete thread"
              tone="danger"
              cancelFocus
              onClose={() => setDeleting(null)}
              onConfirm={() => remove(deleting)}
            >
              <dl className="archive-delete-meta">
                <div>
                  <dt>Project</dt>
                  <dd>{deletingIdentity.projectLabel}</dd>
                </div>
                <div>
                  <dt>Last updated</dt>
                  <dd>{deletingIdentity.timestamp}</dd>
                </div>
                {deletingIdentity.detail ? (
                  <div>
                    <dt>Detail</dt>
                    <dd>{deletingIdentity.detail}</dd>
                  </div>
                ) : null}
              </dl>
              <p>The thread and its messages are removed from this computer. This can’t be undone.</p>
            </ConfirmDialog>
          ) : null}
        </>
      )}
    </>
  );
}
