import { Archive } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { NativeButton, StatusPill } from "../../../ui/native";
import { Empty, Loading } from "../../../product/ui/states";
import { ConfirmDialog } from "../../../ui/Dialog";

/** The project's name over its archived threads. A project that was removed keeps its group, with a neutral Removed tag. */
export function ArchiveGroupHead({ name, removed }: { name: string; removed: boolean }) {
  return <p className="set-grp set-grp-tight">{name}{removed ? <StatusPill tone="idle" label="Removed" /> : null}</p>;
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
  const nameOf = (id: string) => projects?.find((project) => project.id === id)?.name
    ?? allProjects?.find((project) => project.id === id)?.name ?? id;
  const groups = threads === null || !projects ? [] : [
    ...projects.map((project) => ({ key: project.id, name: project.name, removed: false, owned: threads.filter((thread) => !thread.project_removed && thread.project_id === project.id) })),
    ...[...new Set(threads.filter((thread) => !thread.project_removed && !visibleIds.has(thread.project_id)).map((thread) => thread.project_id))].map((id) => ({
      key: id,
      name: nameOf(id),
      removed: false,
      owned: threads.filter((thread) => !thread.project_removed && thread.project_id === id),
    })),
    ...[...new Set(threads.filter((thread) => thread.project_removed).map((thread) => thread.project_id))].map((id) => {
      const owned = threads.filter((thread) => thread.project_removed && thread.project_id === id);
      return { key: id, name: owned[0]?.removed_project_name ?? id, removed: true, owned };
    }),
  ].filter((group) => group.owned.length > 0);
  const orderedThreadIds = groups.flatMap((group) => group.owned.map((thread) => thread.id));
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
                    {group.owned.map((thread) => (
                      <div key={thread.id} role="row" className="set-tr">
                      <span role="cell">{thread.title}</span>
                      <span role="cell" className="t3">{new Date(thread.updated_at).toLocaleDateString([], { day: "numeric", month: "short" })}</span>
                      <span role="cell" className="row-actions">
                        {group.removed ? (
                          <span title="Add the project back to unarchive">
                            <NativeButton size="sm" disabled aria-label={`Unarchive ${thread.title}`}>Unarchive</NativeButton>
                          </span>
                        ) : (
                          <NativeButton
                            ref={(el) => { if (el) rowActionRefs.current.set(thread.id, el); else rowActionRefs.current.delete(thread.id); }}
                            size="sm"
                            disabled={!!restoring}
                            busy={restoring === thread.id}
                            aria-label={`Unarchive ${thread.title}`}
                            onClick={(event) => void restore(thread, event.currentTarget)}
                          >
                            Unarchive
                          </NativeButton>
                        )}
                        <NativeButton
                          ref={group.removed ? (el) => { if (el) rowActionRefs.current.set(thread.id, el); else rowActionRefs.current.delete(thread.id); } : undefined}
                          size="sm"
                          variant="danger"
                          disabled={restoring === thread.id}
                          aria-label={`Delete ${thread.title}`}
                          onClick={() => setDeleting(thread)}
                        >
                          Delete
                        </NativeButton>
                      </span>
                    </div>
                    ))}
                  </div>
                </div>
              </section>
          ))}
          {deleting ? (
            <ConfirmDialog title={`Delete “${deleting.title}”?`} confirmLabel="Delete thread" tone="danger" cancelFocus
              onClose={() => setDeleting(null)} onConfirm={() => remove(deleting)}>
              <p>The thread and its messages are removed from this computer. This can’t be undone.</p>
            </ConfirmDialog>
          ) : null}
        </>
      )}
    </>
  );
}
