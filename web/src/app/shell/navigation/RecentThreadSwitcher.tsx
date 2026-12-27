import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { navigate, type Route } from "../../../product/state/route";
import { resolveRecentThreads, useRecentThreads } from "../../../product/state/navigation/recentThreads";
import { useWorkspace } from "../../../product/state/workspace";
import { Dialog } from "../../../ui/Dialog";
import "./recentThreadSwitcher.css";

function initialIndex(count: number, direction: 1 | -1, firstIsCurrent: boolean): number {
  if (count <= 1) return 0;
  if (direction === -1) return count - 1;
  return firstIsCurrent ? 1 : 0;
}

export function RecentThreadSwitcher({ route }: { route: Route }) {
  const open = useRecentThreads((state) => state.open);
  const direction = useRecentThreads((state) => state.direction);
  const recentIds = useRecentThreads((state) => state.ids);
  const closeSwitcher = useRecentThreads((state) => state.closeSwitcher);

  if (!open) return null;
  return (
    <RecentThreadSwitcherModal
      route={route}
      direction={direction}
      recentIds={recentIds}
      onClose={closeSwitcher}
    />
  );
}

function RecentThreadSwitcherModal({
  route,
  direction,
  recentIds,
  onClose,
}: {
  route: Route;
  direction: 1 | -1;
  recentIds: readonly string[];
  onClose(): void;
}) {
  const threads = useWorkspace((state) => state.threads);
  const projects = useWorkspace((state) => state.projects.data);
  const activeThreadId = route.name === "thread" ? route.id : null;
  const items = useMemo(() => resolveRecentThreads(recentIds, threads), [recentIds, threads]);
  const projectNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const project of projects ?? []) map.set(project.id, project.name);
    return map;
  }, [projects]);

  const [selected, setSelected] = useState(() =>
    initialIndex(items.length, direction, items[0]?.id === activeThreadId),
  );
  const listId = useId();
  const listRef = useRef<HTMLDivElement>(null);

  const clamped = items.length === 0 ? 0 : Math.min(selected, items.length - 1);

  useEffect(() => {
    const active = listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    active?.scrollIntoView?.({ block: "nearest" });
  }, [clamped]);

  const choose = (threadId: string) => {
    onClose();
    navigate({ name: "thread", id: threadId });
  };

  const step = (delta: 1 | -1) => {
    if (items.length === 0) return;
    setSelected((current) => (Math.min(current, items.length - 1) + delta + items.length) % items.length);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      step(1);
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      step(-1);
      return;
    }
    if (event.key === "Tab" && event.ctrlKey && items.length > 0) {
      event.preventDefault();
      event.stopPropagation();
      step(event.shiftKey ? -1 : 1);
      return;
    }
    if (event.key === "Enter") {
      const target = items[clamped];
      if (!target) return;
      event.preventDefault();
      event.stopPropagation();
      choose(target.id);
    }
  };

  const activeOptionId = items[clamped] ? `${listId}-opt-${clamped}` : undefined;

  return (
    <Dialog
      title="Recent threads"
      aria-label="Recent threads"
      className="recent-switcher"
      onClose={onClose}
    >
      {items.length === 0 ? (
        <p className="recent-switcher-empty" onKeyDown={onKeyDown} tabIndex={0} data-dialog-focus>
          No recent threads yet.
        </p>
      ) : (
        <div
          ref={listRef}
          id={listId}
          className="recent-switcher-list"
          role="listbox"
          aria-label="Recent threads"
          aria-activedescendant={activeOptionId}
          tabIndex={0}
          data-dialog-focus
          onKeyDown={onKeyDown}
        >
          {items.map((thread, index) => {
            const isSelected = index === clamped;
            const isCurrent = thread.id === activeThreadId;
            const projectName = projectNames.get(thread.project_id);
            return (
              <button
                key={thread.id}
                id={`${listId}-opt-${index}`}
                type="button"
                role="option"
                tabIndex={-1}
                aria-selected={isSelected}
                className="recent-switcher-item"
                onMouseEnter={() => setSelected(index)}
                onClick={() => choose(thread.id)}
              >
                <span className="recent-switcher-main">
                  <span className="recent-switcher-title">{thread.title || "Untitled thread"}</span>
                  {projectName ? <span className="recent-switcher-meta">{projectName}</span> : null}
                </span>
                {isCurrent ? <span className="recent-switcher-badge">Current</span> : null}
              </button>
            );
          })}
        </div>
      )}
    </Dialog>
  );
}
