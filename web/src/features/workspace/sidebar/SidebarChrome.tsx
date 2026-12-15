import { SyncFooter, useSignedInAccount } from "../../account";
import { useLayoutWidth } from "../../../lib/useLayout";
import { Brain, ChartColumn, Clock, Folder, GitPullRequest, Plus, Search, Settings } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { routeHref, type Route } from "../../../product/state/route";
import { useSidebarWidth } from "../../../product/shell/sidebarWidth";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ProviderLogo, resolveProviderBrand, type ProviderBrand } from "../../../product/ui/ProviderLogo";
import { DisclosureRow, NativeButton, PaneSplitter } from "../../../ui/native";
import { UpdatePill } from "../app-chrome/Updates";
import { CrewNavRow } from "../../crew";
import { IssuesNav } from "../../issues";
import { PullsCount } from "../../pulls";
import { SkillsNav } from "../../skills";
import { undoLabel, undoLatest, useUndoNotice } from "./threadUndo";
import "./sidebarEngines.css";
import "./sidebarRedesign.css";

const MIN_WIDTH = 180;
const MAX_WIDTH = 420;
const clampWidth = (width: number) => Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.round(width)));

/** Resizes live through a CSS variable; the preference saves when the drag ends. */
export function SidebarRail() {
  const width = useSidebarWidth();
  const setWidth = useUi((state) => state.setSidebarWidth);
  const resetWidth = useUi((state) => state.resetSidebarWidth);
  const wrapRef = useRef<HTMLDivElement>(null);
  const unclamped = useRef(width);
  const latest = useRef(width);
  const preview = (next: number) =>
    document.querySelector<HTMLElement>(".shell")?.style.setProperty("--sidebar-w", `${next}px`);

  useEffect(() => {
    unclamped.current = width;
    latest.current = width;
  }, [width]);

  useLayoutEffect(() => {
    const sep = wrapRef.current?.querySelector<HTMLElement>('[role="separator"]');
    if (!sep) return;
    sep.setAttribute("aria-valuenow", String(width));
    sep.setAttribute("aria-valuemin", String(MIN_WIDTH));
    sep.setAttribute("aria-valuemax", String(MAX_WIDTH));
    sep.setAttribute("title", "Drag to resize");
  }, [width]);

  return (
    <div ref={wrapRef} className="sidebar-rail-wrap" onDoubleClick={resetWidth}>
      <PaneSplitter
        orientation="vertical"
        label="Resize sidebar"
        className="sidebar-rail"
        onDelta={(px) => {
          unclamped.current += px;
          latest.current = clampWidth(unclamped.current);
          preview(latest.current);
        }}
        onResizeEnd={() => {
          const next = latest.current;
          unclamped.current = next;
          setWidth(next);
        }}
      />
    </div>
  );
}

function UndoNotice() {
  const notice = useUndoNotice((state) => state.notice);
  if (!notice) return null;
  const summary = notice.count === 1 ? notice.action : `${notice.action} ${notice.count}`;
  return (
    <div className="undo-notice" role="status">
      <span>{summary},</span>
      <button type="button" onClick={() => void undoLatest()}>
        {undoLabel()}
      </button>
    </div>
  );
}

export function SidebarTopBar({ route, onQuickJump }: { route: Route; onQuickJump: () => void }) {
  const isMac = /mac/i.test(navigator.platform);
  return (
    <div className="sidebar-search sidebar-toprow">
      <button type="button" className="search-trigger" title={isMac ? "Quick jump (⌘K)" : "Quick jump (Ctrl+K)"} onClick={onQuickJump}>
        <Search size={14} aria-hidden />
        <span>Quick jump</span>
        <kbd>{isMac ? "⌘K" : "Ctrl K"}</kbd>
      </button>
      <a
        className="sidebar-new-btn"
        href={routeHref({ name: "new", projectId: null })}
        aria-label="New thread"
        title={isMac ? "New thread (⌘N)" : "New thread (Ctrl+N)"}
        aria-current={route.name === "new" || route.name === "home" ? "page" : undefined}
      >
        <Plus size={15} aria-hidden />
      </a>
    </div>
  );
}

function NavRow({
  label,
  icon,
  route,
  current,
}: {
  label: string;
  icon: ReactNode;
  route: Route;
  current: boolean;
}) {
  return (
    <a className="nav-row" href={routeHref(route)} aria-current={current ? "page" : undefined}>
      {icon}
      <span className="nav-row-label">{label}</span>
      {label === "Pull requests" ? <PullsCount /> : null}
    </a>
  );
}

/** The labelled places to go. Console, Ledger and Reading list them under the search row. */
export function SidebarNav({ route, ledger: _ledger }: { route: Route; ledger?: boolean }) {
  const workspaceRoute =
    route.name === "skills" ||
    route.name === "tasks" ||
    (route.name === "settings" && route.section === "tasks") ||
    route.name === "memory" ||
    route.name === "usage";
  const [workspaceOpen, setWorkspaceOpen] = useState(workspaceRoute);
  useEffect(() => {
    if (workspaceRoute) setWorkspaceOpen(true);
  }, [workspaceRoute]);

  return (
    <div className="sidebar-nav">
      <CrewNavRow route={route} />
      <NavRow
        label="Pull requests"
        icon={<GitPullRequest size={15} aria-hidden />}
        route={{ name: "pulls" }}
        current={route.name === "pulls"}
      />
      <IssuesNav current={route.name === "issues"} />
      <DisclosureRow
        title="Workspace"
        open={workspaceOpen}
        onOpenChange={setWorkspaceOpen}
        className="sidebar-ws-disclosure"
      >
        {workspaceOpen ? (
          <div className="sidebar-ws-list">
            <SkillsNav route={route} showHeader={false} />
            <NavRow
              label="Scheduled"
              icon={<Clock size={14} aria-hidden />}
              route={{ name: "tasks" }}
              current={route.name === "tasks" || (route.name === "settings" && route.section === "tasks")}
            />
            <NavRow
              label="Memory"
              icon={<Brain size={14} aria-hidden />}
              route={{ name: "memory" }}
              current={route.name === "memory"}
            />
            <NavRow
              label="Usage"
              icon={<ChartColumn size={14} aria-hidden />}
              route={{ name: "usage" }}
              current={route.name === "usage"}
            />
          </div>
        ) : null}
      </DisclosureRow>
    </div>
  );
}

export function SidebarProjectsHeader({
  files,
  activeOnly,
  onActiveOnlyChange,
  onToggleFiles,
  onAddProject,
  filterSlot,
}: {
  files: boolean;
  activeOnly: boolean;
  onActiveOnlyChange: (activeOnly: boolean) => void;
  onToggleFiles: () => void;
  onAddProject: () => void;
  filterSlot: ReactNode;
}) {
  const allTabRef = useRef<HTMLButtonElement>(null);
  const activeTabRef = useRef<HTMLButtonElement>(null);
  const selectTab = (nextActive: boolean, moveFocus = false) => {
    onActiveOnlyChange(nextActive);
    if (moveFocus) (nextActive ? activeTabRef : allTabRef).current?.focus();
  };
  const onFilterKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
      event.preventDefault();
      selectTab(!activeOnly, true);
    } else if (event.key === "Home") {
      event.preventDefault();
      selectTab(false, true);
    } else if (event.key === "End") {
      event.preventDefault();
      selectTab(true, true);
    }
  };

  return (
    <div className="side-label sidebar-proj-hd">
      <span>Projects</span>
      <span className="side-label-tools sidebar-proj-ctrls">
        {!files ? (
          <div className="sidebar-thread-filter" role="tablist" aria-label="Thread filter" onKeyDown={onFilterKeyDown}>
            <button
              ref={allTabRef}
              type="button"
              role="tab"
              className="sidebar-filter-tab"
              tabIndex={!activeOnly ? 0 : -1}
              aria-selected={!activeOnly}
              onClick={() => selectTab(false)}
            >
              All
            </button>
            <button
              ref={activeTabRef}
              type="button"
              role="tab"
              className="sidebar-filter-tab"
              tabIndex={activeOnly ? 0 : -1}
              aria-selected={activeOnly}
              onClick={() => selectTab(true)}
            >
              Active
            </button>
          </div>
        ) : null}
        <button
          type="button"
          className="sidebar-hd-ic"
          aria-label="Toggle project files"
          aria-pressed={files}
          title={files ? "Back to threads" : "Files"}
          onClick={onToggleFiles}
        >
          <Folder size={13} aria-hidden />
        </button>
        {!files ? (
          <>
            {filterSlot}
            <NativeButton
              variant="ghost"
              size="sm"
              className="icon-btn"
              aria-label="Add project"
              title="Add project"
              onClick={onAddProject}
              icon={<Plus size={14} aria-hidden />}
            />
          </>
        ) : null}
      </span>
    </div>
  );
}

export function SidebarFoot({ route }: { route: Route }) {
  const account = useSignedInAccount();
  const layout = useLayoutWidth();
  const engines = useWorkspace((state) => state.engines.data);
  const activeEngines = (engines ?? []).filter((engine) => engine.installed);
  const brands: ProviderBrand[] = [];
  for (const engine of activeEngines) {
    const brand = resolveProviderBrand(engine);
    if (!brands.includes(brand)) {
      brands.push(brand);
      if (brands.length >= 3) break;
    }
  }
  // Signed in, the footer shows the avatar, the sync status and the gear. In a narrow window the status
  // is one icon in the title bar and the footer keeps its plain Settings row.
  const synced = account !== null && layout !== "small" && layout !== "phone";
  const current = route.name === "settings" && route.section !== "tasks";
  return (
    <div className="sidebar-foot">
      <UndoNotice />
      <UpdatePill />
      {synced ? (
        <SyncFooter view={account.view} reload={account.reload} settingsCurrent={current} />
      ) : (
        <div className="sidebar-foot-row">
          <NavRow label="Settings" icon={<Settings size={15} aria-hidden />} route={{ name: "settings", section: null }} current={current} />
          {activeEngines.length > 0 ? (
            <a
              className="sidebar-engines-pill"
              href={routeHref({ name: "settings", section: "providers" })}
              aria-current={route.name === "settings" && route.section === "providers" ? "page" : undefined}
              title={`${activeEngines.map((engine) => engine.name).join(", ")} active`}
              aria-label={`${activeEngines.length} active ${activeEngines.length === 1 ? "engine" : "engines"}: ${activeEngines.map((engine) => engine.name).join(", ")}`}
            >
              <i className="sidebar-engines-dot" aria-hidden="true" />
              <span className="sidebar-engines-icons">
                {brands.map((brand) => (
                  <ProviderLogo key={brand} provider={brand} size={13} decorative />
                ))}
              </span>
              <span className="sidebar-engines-label">Engines</span>
              <span className="sidebar-engines-count">{activeEngines.length}</span>
            </a>
          ) : null}
        </div>
      )}
    </div>
  );
}
