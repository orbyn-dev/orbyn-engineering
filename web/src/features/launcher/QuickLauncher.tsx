import { Check, Loader2, MessageSquare, Search, SquarePen } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useUi } from "../../product/state/ui";
import { useWaitingThreadIds } from "../../product/state/waitingThreads";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { buildQuickLauncherModel, type QuickLauncherRow } from "./model";
import { useQuickLauncher } from "./runtime";
import "./launcher.css";

export interface QuickLauncherProps {
  now?: number;
  onFocusThread?(threadId: string): void;
  onNewThread?(projectId: string | null, draft: string | null): void;
  onClose?(): void;
}

function rowGlyph(row: QuickLauncherRow) {
  if (row.kind === "new") return <SquarePen size={14} aria-hidden />;
  if (row.statusKind === "needs") return <span className="menubar-dot" aria-label="Needs you" />;
  if (row.statusKind === "running") return <Loader2 size={14} className="spin" aria-label="Running" />;
  if (row.statusKind === "finished") return <Check size={14} aria-label="Finished" />;
  return <MessageSquare size={14} aria-hidden />;
}

/**
 * Quick launcher window (Pass 514 `quick-launcher`, `quick-launcher-results`, `quick-launcher-empty`).
 * Single column, never scrolls sideways.
 */
export function QuickLauncher({ now, onFocusThread, onNewThread, onClose }: QuickLauncherProps) {
  const threadsMap = useWorkspace((state) => state.threads);
  const visibleProjects = useVisibleProjects();
  const approvals = useWorkspace((state) => state.approvals.data);
  const terminalWaitingIds = useWaitingThreadIds();
  const draftProject = useUi((state) => state.draftProject);
  const launcherClient = useQuickLauncher((state) => state.client);
  const hideQuickLauncher = useQuickLauncher((state) => state.hideQuickLauncher);
  const runAction = useQuickLauncher((state) => state.runAction);

  const listId = useId();
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const resetOnOpen = useCallback(() => {
    setQuery("");
    setActive(0);
    inputRef.current?.focus();
  }, []);

  const model = useMemo(
    () =>
      buildQuickLauncherModel({
        query,
        projects: visibleProjects ?? [],
        threads: Object.values(threadsMap),
        approvals,
        terminalWaitingIds,
        draftProject,
        now,
      }),
    [query, visibleProjects, threadsMap, approvals, terminalWaitingIds, draftProject, now],
  );

  useEffect(() => {
    inputRef.current?.focus();
    const onFocus = () => resetOnOpen();
    window.addEventListener("focus", onFocus);
    let mounted = true;
    let stopOpened: (() => void) | undefined;
    if (launcherClient) {
      void launcherClient
        .on("quick_launcher://opened", () => resetOnOpen())
        .then((stop) => {
          if (mounted) stopOpened = stop;
          else stop();
        })
        .catch(() => undefined);
    }
    return () => {
      mounted = false;
      window.removeEventListener("focus", onFocus);
      stopOpened?.();
    };
  }, [launcherClient, resetOnOpen]);

  const total = model.flatRows.length;
  const clampedActive = total > 0 ? Math.min(active, total - 1) : 0;
  const activeOptionId = total > 0 ? `${listId}-option-${clampedActive}` : undefined;

  useEffect(() => {
    if (!activeOptionId) return;
    document.getElementById(activeOptionId)?.scrollIntoView?.({ block: "nearest" });
  }, [activeOptionId]);

  const close = () => {
    if (onClose) onClose();
    else void hideQuickLauncher();
  };

  const pick = (row: QuickLauncherRow | undefined) => {
    if (!row) return;
    if (row.kind === "new") {
      if (onNewThread) onNewThread(row.projectId, row.draft);
      else void runAction({ type: "new_thread", project_id: row.projectId, draft: row.draft });
      return;
    }
    if (onFocusThread) onFocusThread(row.thread.id);
    else void runAction({ type: "focus_thread", thread_id: row.thread.id });
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Escape") {
      event.preventDefault();
      close();
      return;
    }
    if (event.target !== inputRef.current) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (total === 0) return;
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((clampedActive + step + total) % total);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      pick(model.flatRows[clampedActive]);
    }
  };

  let runningIndex = 0;

  return (
    <div className="ql-dialog" role="dialog" aria-label="Quick launcher" onKeyDown={onKeyDown}>
      <div className="ql-search">
        <Search size={16} aria-hidden />
        <input
          ref={inputRef}
          autoFocus
          role="combobox"
          aria-autocomplete="list"
          aria-expanded
          aria-controls={listId}
          aria-activedescendant={activeOptionId}
          aria-label="Find a chat or start a new one"
          placeholder="Find a chat or start a new one"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setActive(0);
          }}
        />
        <button type="button" className="ql-esc" aria-label="Close quick launcher" onClick={close}>Esc</button>
      </div>

      <div id={listId} className="ql-list" role="listbox" aria-label="Quick launcher options">
        {model.groups.map((group) => (
          <div key={group.id}>
            <div className="ql-group">{group.label}</div>
            {group.rows.map((row) => {
              const index = runningIndex++;
              const isSelected = index === clampedActive;
              const optionId = `${listId}-option-${index}`;
              return (
                <button
                  key={row.key}
                  id={optionId}
                  type="button"
                  role="option"
                  tabIndex={-1}
                  onMouseDown={event => event.preventDefault()}
                  aria-selected={isSelected}
                  className="ql-row"
                  data-active={isSelected || undefined}
                  onMouseMove={() => setActive(index)}
                  onClick={() => pick(row)}
                >
                  <span className="ql-row-glyph">{rowGlyph(row)}</span>
                  <span className="ql-row-body">
                    <span className="ql-row-title">
                      {row.kind === "new" ? row.label : row.thread.title}
                    </span>
                    {row.kind === "thread" ? (
                      <span className="ql-row-sub">
                        {row.projectName} · {row.stateSummary}
                      </span>
                    ) : null}
                  </span>
                  <span className="ql-row-trail">
                    {row.kind === "thread" ? row.age : isSelected ? "↵" : null}
                  </span>
                </button>
              );
            })}
          </div>
        ))}
        {model.noActiveThreads ? (
          <div className="ql-empty">No chats need attention.</div>
        ) : null}
      </div>

      <div className="ql-foot">
        <span>↵ Open</span>
        <span>↑ ↓ Move</span>
        <span>Esc Close</span>
      </div>
    </div>
  );
}
