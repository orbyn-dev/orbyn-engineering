import { Brain, Plus } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { ApiFailure } from "../../api/client";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import { toFailure } from "../../lib/useAsync";
import { routeHref } from "../../product/state/route";
import { ErrorState, Loading } from "../../product/ui/states";
import { NativeButton, StatusPill } from "../../ui/native";
import { AddMemoryDialog } from "./AddMemoryDialog";
import { createMemory, listMemories, onProjectMemoryAdded } from "./api";
import { MemoryDrawer, statusLabel, statusTone } from "./MemoryDrawer";
import "./memory.css";

/**
 * Inline right-panel tab showing project-scoped remembered facts for the active thread.
 * Allows inspecting a memory inline, adding new memories, and navigating to the full Memory page.
 */
export function ProjectMemoryPanel(props: {
  projectId: string | null | undefined;
  projectName?: string | null;
}) {
  return <ProjectEntries key={props.projectId} {...props} />;
}

function ProjectEntries({ projectId, projectName }: Parameters<typeof ProjectMemoryPanel>[0]) {
  const [entries, setEntries] = useState<MemoryEntry[] | null>(null);
  const [loading, setLoading] = useState(Boolean(projectId));
  const [error, setError] = useState<ApiFailure | null>(null);
  const [selected, setSelected] = useState<MemoryEntry | null>(null);
  const [adding, setAdding] = useState(false);
  const [reloadTick, setReloadTick] = useState(0);

  const load = useCallback(() => setReloadTick((tick) => tick + 1), []);

  useEffect(() => onProjectMemoryAdded((id) => {
    if (id === projectId) load();
  }), [load, projectId]);

  useEffect(() => {
    if (!projectId) {
      setEntries(null);
      setLoading(false);
      setError(null);
      return;
    }
    const abort = new AbortController();
    setLoading(true);
    setError(null);
    listMemories({ scope: "project", project_id: projectId }, abort.signal).then(
      (data) => {
        if (abort.signal.aborted) return;
        const visible = data.entries.filter((item) =>
          item.scope === "project" && item.project_id === projectId && item.status !== "pending");
        setEntries(visible);
        setSelected((current) =>
          current ? visible.find((item) => item.id === current.id) ?? null : null,
        );
        setLoading(false);
      },
      (failure) => {
        if (abort.signal.aborted) return;
        setError(toFailure(failure));
        setLoading(false);
      },
    );
    return () => abort.abort();
  }, [projectId, reloadTick]);

  useEffect(() => {
    if (selected === null || adding) return;
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      const live = ":not([data-closing]):not([inert])";
      if (document.querySelector(`dialog[open], [aria-modal='true'], [data-menu-root]${live}, [data-popover-root]${live}`)) return;
      event.preventDefault();
      event.stopPropagation();
      setSelected(null);
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [selected, adding]);

  if (!projectId) {
    return (
      <div className="mem-panel">
        <div className="mem-panel-body">
          <div className="mem-panel-empty">
            <Brain size={20} strokeWidth={1.5} aria-hidden />
            <b>No project linked</b>
          </div>
        </div>
      </div>
    );
  }

  const populated = !loading && !error && entries !== null && entries.length > 0;

  return (
    <div className="mem-panel">
      {selected ? (
        <MemoryDrawer
          entry={selected}
          projectName={projectName}
          readOnly
          inline
          onClose={() => setSelected(null)}
        />
      ) : (
        <>
          {populated ? (
            <div className="mem-panel-head">
              <span className="mem-count">
                {entries.length === 1 ? "1 memory" : `${entries.length} memories`}
              </span>
              <NativeButton size="sm" variant="secondary" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setAdding(true)}>
                Add memory
              </NativeButton>
            </div>
          ) : null}
          <div className="mem-panel-body">
            {loading && !entries ? (
              <Loading label="Loading project memory" rows={3} />
            ) : error ? (
              <ErrorState title="Couldn't load memory" failure={error} onRetry={load} compact />
            ) : !entries || entries.length === 0 ? (
              <div className="mem-panel-empty">
                <Brain size={20} strokeWidth={1.5} aria-hidden />
                <b>No project memories</b>
                <NativeButton size="sm" variant="secondary" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setAdding(true)}>
                  Add memory
                </NativeButton>
              </div>
            ) : (
              <ul className="mem-list" aria-label="Project memories">
                {entries.map((item) => (
                  <li key={item.id}>
                    <button
                      type="button"
                      className="mem-row"
                      onClick={() => setSelected(item)}
                    >
                      <div className="mem-row-top">
                        <span className="mem-row-title">{item.title}</span>
                        <StatusPill tone={statusTone[item.status]} label={statusLabel[item.status]} />
                      </div>
                      <p className="mem-row-lesson">{item.lesson}</p>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}

      <footer className="mem-panel-foot">
        <span>{projectName ?? "Project"}</span>
        <a className="link" href={routeHref({ name: "memory", projectId })}>
          Manage
        </a>
      </footer>

      {adding ? (
        <AddMemoryDialog
          projects={[{ id: projectId, name: projectName ?? "This project" }]}
          defaultProjectId={projectId}
          onSave={async (input) => {
            await createMemory(input);
          }}
          onClose={() => setAdding(false)}
        />
      ) : null}
    </div>
  );
}
