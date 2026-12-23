import { memo, useRef, type KeyboardEvent } from "react";
import { BriefcaseBusiness, Plus, Puzzle, Settings, Terminal } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import type { ProjectDockSummary } from "./projectDockModel";
import "./projectDock.css";

interface ProjectDockProps {
  variant: "rail" | "strip";
  summaries: readonly ProjectDockSummary[];
  projectFilter: readonly string[];
  route: Route;
  onSelectAll: () => void;
  onSelectProject: (projectId: string) => void;
  onAddProject: () => void;
}

function handleTablistKey(
  event: KeyboardEvent<HTMLDivElement>,
  orientation: "vertical" | "horizontal",
) {
  const prevKey = orientation === "vertical" ? "ArrowUp" : "ArrowLeft";
  const nextKey = orientation === "vertical" ? "ArrowDown" : "ArrowRight";
  if (
    event.key !== prevKey &&
    event.key !== nextKey &&
    event.key !== "Home" &&
    event.key !== "End"
  ) {
    return;
  }
  const tabs = [
    ...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]'),
  ];
  if (tabs.length === 0) return;
  const current = tabs.indexOf(document.activeElement as HTMLButtonElement);
  if (current < 0) return;
  event.preventDefault();
  const nextIndex =
    event.key === "Home"
      ? 0
      : event.key === "End"
        ? tabs.length - 1
        : event.key === nextKey
          ? (current + 1) % tabs.length
          : (current - 1 + tabs.length) % tabs.length;
  tabs[nextIndex]?.focus();
}

export const ProjectDock = memo(function ProjectDock({
  variant,
  summaries,
  projectFilter,
  route,
  onSelectAll,
  onSelectProject,
  onAddProject,
}: ProjectDockProps) {
  const listRef = useRef<HTMLDivElement>(null);
  if (summaries.length === 0) return null;

  const allActive = projectFilter.length === 0;
  const focusedId = projectFilter.length === 1 ? projectFilter[0] ?? null : null;
  const anyAttention = summaries.some(
    (entry) => entry.approvalCount > 0 || entry.failedCount > 0 || entry.isLive,
  );
  const workCurrent = ["pulls", "issues", "tasks", "usage", "skills", "memory", "security-review"].includes(route.name);

  if (variant === "strip") {
    return (
      <div
        className="studio-dock-strip"
        data-studio-plane="dock"
        data-drawer-project-switcher="true"
      >
        <button
          type="button"
          className="studio-dpill"
          data-dock-action="inbox"
          data-drawer-project="inbox"
          aria-pressed={allActive}
          aria-label="All projects and Inbox"
          onClick={onSelectAll}
        >
          Inbox
        </button>
        <div
          ref={listRef}
          className="studio-dock-strip-list"
          role="tablist"
          aria-label="Switch project"
          aria-orientation="horizontal"
          onKeyDown={(event) => handleTablistKey(event, "horizontal")}
        >
          {summaries.map((entry) => {
            const selected = focusedId === entry.project.id;
            const ariaLabel = entry.statusLabel
              ? `${entry.project.name}, ${entry.statusLabel}`
              : entry.project.name;
            return (
              <button
                key={entry.project.id}
                type="button"
                role="tab"
                className="studio-dpill"
                data-project-tile={entry.project.id}
                data-drawer-project={entry.project.id}
                aria-selected={selected}
                aria-label={ariaLabel}
                title={entry.project.name}
                onClick={() => onSelectProject(entry.project.id)}
              >
                <span
                  className={`studio-dpill-dot project-color-${entry.color}`}
                  aria-hidden="true"
                />
                <span>{entry.project.name}</span>
                {entry.isLive && !entry.badge ? (
                  <span
                    className="studio-dpill-live"
                    data-project-live="true"
                    aria-hidden="true"
                  />
                ) : null}
                {entry.badge ? (
                  <span
                    className={
                      entry.badge.kind === "bad"
                        ? "studio-dpill-badge is-bad"
                        : "studio-dpill-badge"
                    }
                    data-project-badge={entry.badge.text}
                    aria-hidden="true"
                  >
                    {entry.badge.text}
                  </span>
                ) : null}
              </button>
            );
          })}
        </div>
        <button
          type="button"
          className="studio-dpill-add"
          data-dock-action="add-project"
          aria-label="Add project workspace"
          title="Add project"
          onClick={onAddProject}
        >
          <Plus size={13} aria-hidden />
        </button>
      </div>
    );
  }

  return (
    <div className="studio-dock" data-studio-plane="dock" aria-label="Projects dock">
      <button
        type="button"
        className="studio-dock-brand"
        data-dock-action="inbox"
        aria-pressed={allActive}
        aria-label="All projects and Inbox"
        title="All projects & Inbox"
        onClick={onSelectAll}
      >
        <Terminal size={17} aria-hidden />
        {anyAttention ? (
          <span className="studio-dock-brand-dot" aria-hidden="true" />
        ) : null}
      </button>

      <span className="studio-dock-sep" aria-hidden="true" />

      <div
        ref={listRef}
        className="studio-dock-tiles"
        role="tablist"
        aria-label="Project workspaces"
        aria-orientation="vertical"
        onKeyDown={(event) => handleTablistKey(event, "vertical")}
      >
        {summaries.map((entry) => {
          const selected = focusedId === entry.project.id;
          const ariaLabel = entry.statusLabel
            ? `${entry.project.name}, ${entry.statusLabel}`
            : entry.project.name;
          return (
            <button
              key={entry.project.id}
              type="button"
              role="tab"
              className="studio-proj-tile"
              data-project-tile={entry.project.id}
              aria-selected={selected}
              aria-label={ariaLabel}
              title={entry.project.name}
              onClick={() => onSelectProject(entry.project.id)}
            >
              <span>{entry.monogram}</span>
              <span
                className={`studio-proj-dot project-color-${entry.color}`}
                aria-hidden="true"
              />
              {entry.isLive ? (
                <span
                  className={
                    entry.badge ? "studio-proj-live is-secondary" : "studio-proj-live"
                  }
                  data-project-live="true"
                  aria-hidden="true"
                />
              ) : null}
              {entry.badge ? (
                <span
                  className={
                    entry.badge.kind === "bad"
                      ? "studio-proj-badge is-bad"
                      : "studio-proj-badge"
                  }
                  data-project-badge={entry.badge.text}
                  aria-hidden="true"
                >
                  {entry.badge.text}
                </span>
              ) : null}
            </button>
          );
        })}
      </div>

      <button
        type="button"
        className="studio-dock-add"
        data-dock-action="add-project"
        aria-label="Add project workspace"
        title="Add project"
        onClick={onAddProject}
      >
        <Plus size={15} aria-hidden />
      </button>

      <span className="studio-dock-spacer" aria-hidden="true" />

      <div
        className="studio-dock-utils"
        data-dock-utils="true"
        role="group"
        aria-label="Global utilities"
      >
        <a
          className="studio-dock-util"
          href={routeHref({ name: "pulls" })}
          aria-label="Workspace work"
          title="Work & Reviews"
          aria-current={workCurrent ? "page" : undefined}
        >
          <BriefcaseBusiness size={16} aria-hidden />
        </a>
        <a
          className="studio-dock-util"
          href={routeHref({ name: "plugins" })}
          aria-label="Workspace plugins"
          title="Plugins"
          aria-current={route.name === "plugins" ? "page" : undefined}
        >
          <Puzzle size={16} aria-hidden />
        </a>
        <a
          className="studio-dock-util"
          href={routeHref({ name: "settings", section: null })}
          aria-label="Workspace settings"
          title="Settings"
          aria-current={route.name === "settings" ? "page" : undefined}
        >
          <Settings size={16} aria-hidden />
        </a>
      </div>
    </div>
  );
});
