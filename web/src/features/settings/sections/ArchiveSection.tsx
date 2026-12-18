import { Archive } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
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
  const [threads, setThreads] = useState<Thread[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [restoring, setRestoring] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Thread | null>(null);
  useEffect(() => {
    const abort = new AbortController();
    api.archivedThreads(abort.signal).then(
      (list) => setThreads(list.sort((a, b) => b.updated_at.localeCompare(a.updated_at))),
      (failure: unknown) => {
        if (!abort.signal.aborted) setError(toFailure(failure).message);
      },
    );
    return () => abort.abort();
  }, []);
  const remove = async (thread: Thread) => {
    await api.deleteThread(thread.id);
    setThreads(current => current?.filter(entry => entry.id !== thread.id) ?? null);
  };
  const restore = async (thread: Thread) => {
    if (restoring || thread.project_removed) return;
    setRestoring(thread.id);
    setError(null);
    try {
      const restored = await api.patchThread(thread.id, { archived: false });
      useWorkspace.getState().putThread(restored);
      setThreads(current => current?.filter(entry => entry.id !== thread.id) ?? null);
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setRestoring(null);
    }
  };
  // The sidebar's order first, then the projects that were removed, each under the name it had.
  const groups = threads === null || !projects ? [] : [
    ...projects.map((project) => ({ key: project.id, name: project.name, removed: false, owned: threads.filter((thread) => !thread.project_removed && thread.project_id === project.id) })),
    ...[...new Set(threads.filter((thread) => thread.project_removed).map((thread) => thread.project_id))].map((id) => {
      const owned = threads.filter((thread) => thread.project_removed && thread.project_id === id);
      return { key: id, name: owned[0]?.removed_project_name ?? id, removed: true, owned };
    }),
  ].filter((group) => group.owned.length > 0);
  return (
    <>
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
      {error && !threads ? null : !threads || !projects ? (
        <Loading label="Loading archived threads" rows={3} />
      ) : groups.length === 0 ? (
        <div className="archive-empty">
          <Archive className="archive-empty-icon" size={20} strokeWidth={1.5} aria-hidden />
          <Empty title="No archived chats">
            <p>Chats you archive from the sidebar appear here.</p>
          </Empty>
        </div>
      ) : (
        <>
          {groups.map((group) => (
              <section key={group.key} aria-label={group.name}>
                <ArchiveGroupHead name={group.name} removed={group.removed} />
                <div className="set-tbl-scroll">
                  <div className="set-tbl set-archive-tbl" role="table" aria-label={`Archived threads in ${group.name}`}>
                    {group.owned.map((thread) => (
                      <div key={thread.id} role="row" className="set-tr">
                      <span role="cell">{thread.title}</span>
                      <span role="cell" className="t3">{new Date(thread.updated_at).toLocaleDateString("en-GB", { day: "numeric", month: "short" })}</span>
                      <span role="cell" className="row-actions">
                        {group.removed ? (
                          <span title="Add the project back to unarchive">
                            <NativeButton size="sm" disabled>Unarchive</NativeButton>
                          </span>
                        ) : (
                          <NativeButton
                            size="sm"
                            disabled={!!restoring}
                            busy={restoring === thread.id}
                            onClick={() => void restore(thread)}
                          >
                            Unarchive
                          </NativeButton>
                        )}
                        <NativeButton size="sm" variant="danger" disabled={restoring === thread.id} onClick={() => setDeleting(thread)}>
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
