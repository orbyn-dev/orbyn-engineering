import { memo, type MouseEvent } from "react";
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

function isPlainClick(event: MouseEvent): boolean {
  return (
    event.button === 0 &&
    !event.metaKey &&
    !event.ctrlKey &&
    !event.shiftKey &&
    !event.altKey
  );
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
  if (summaries.length === 0) return null;

  const allActive = projectFilter.length === 0;
  const focusedId = projectFilter.length === 1 ? projectFilter[0] ?? null : null;
  const anyAttention = summaries.some(
    (entry) => entry.approvalCount > 0 || entry.failedCount > 0 || entry.isLive,
  );
  const workCurrent = ["pulls", "issues", "tasks", "usage", "skills", "memory", "security-review"].includes(route.name);

  if (variant === "strip") {
    return (
      <div className="studio-dock-strip-wrap" data-studio-plane="dock" data-drawer-project-switcher="true">
        <nav className="studio-dock-strip" aria-label="Projects">
          <button
            type="button"
            className="studio-dpill"
            data-dock-action="inbox"
            data-drawer-project="inbox"
            aria-pressed={allActive}
            aria-label="All projects"
            onClick={onSelectAll}
          >
            All
          </button>
          <div className="studio-dock-strip-list" role="group" aria-label="Project workspaces">
            {summaries.map((entry) => {
              const selected = focusedId === entry.project.id;
              const ariaLabel = entry.statusLabel
                ? `${entry.project.name}, ${entry.statusLabel}`
                : entry.project.name;
              return (
                <a
                  key={entry.project.id}
                  className="studio-dpill"
                  href={routeHref({ name: "project", projectId: entry.project.id })}
                  data-project-tile={entry.project.id}
                  data-drawer-project={entry.project.id}
                  aria-current={selected ? "page" : undefined}
                  aria-label={ariaLabel}
                  title={entry.project.name}
                  onClick={(event) => {
                    if (!isPlainClick(event)) return;
                    event.preventDefault();
                    event.stopPropagation();
                    onSelectProject(entry.project.id);
                  }}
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
                </a>
              );
            })}
          </div>
        </nav>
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
    <nav className="studio-dock" data-studio-plane="dock" aria-label="Projects">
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

      <div className="studio-dock-tiles" role="group" aria-label="Project workspaces">
        {summaries.map((entry) => {
          const selected = focusedId === entry.project.id;
          const ariaLabel = entry.statusLabel
            ? `${entry.project.name}, ${entry.statusLabel}`
            : entry.project.name;
          return (
            <a
              key={entry.project.id}
              className="studio-proj-tile"
              href={routeHref({ name: "project", projectId: entry.project.id })}
              data-project-tile={entry.project.id}
              aria-current={selected ? "page" : undefined}
              aria-label={ariaLabel}
              title={entry.project.name}
              onClick={(event) => {
                if (!isPlainClick(event)) return;
                event.preventDefault();
                event.stopPropagation();
                onSelectProject(entry.project.id);
              }}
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
            </a>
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
    </nav>
  );
});
