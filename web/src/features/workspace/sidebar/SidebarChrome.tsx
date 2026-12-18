import { SyncFooter, useAccountAvailable, useSignedInAccount } from "../../account";
import { useLayoutWidth } from "../../../lib/useLayout";
import { Activity, Archive, ArrowLeft, BriefcaseBusiness, CircleUserRound, Clock, GitPullRequest, Plus, Puzzle, Search, Settings, SquarePen, Users } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { routeHref, type Route } from "../../../product/state/route";
import { useSidebarWidth } from "../../../product/shell/sidebarWidth";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { DisclosureRow, NativeButton, PaneSplitter } from "../../../ui/native";
import { UpdatePill } from "../app-chrome/Updates";
import { CrewNavRow, useCrewFlag, useSharedNeeds } from "../../crew";
import { IssuesNav } from "../../issues";
import { PullsCount } from "../../pulls";
import { undoLabel, undoLatest, useUndoNotice } from "./threadUndo";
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
  const focused = useWorkspace((state) => route.name === "thread" ? state.threads[route.id]?.project_id : null);
  const filter = useUi((state) => state.projectFilter);
  const projectId = route.name === "project" || route.name === "new"
    ? route.projectId : focused ?? (filter.length === 1 ? filter[0] ?? null : null);
  return (
    <div className="sidebar-actions">
      <a className="nav-row" href={routeHref({ name: "new", projectId })}
        title={isMac ? "New chat (⌘N)" : "New chat (Ctrl+N)"}
        aria-current={route.name === "new" || route.name === "home" ? "page" : undefined}>
        <SquarePen size={16} aria-hidden />
        <span className="nav-row-label">New chat</span>
      </a>
      <button type="button" className="nav-row" onClick={onQuickJump} title={isMac ? "Search chats (⌘K)" : "Search chats (Ctrl+K)"} aria-keyshortcuts={isMac ? "Meta+K" : "Control+K"}>
        <Search size={16} aria-hidden />
        <span className="nav-row-label">Search chats</span>
        <kbd aria-hidden>{isMac ? "⌘K" : "Ctrl K"}</kbd>
      </button>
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
      {label === "Reviews" ? <PullsCount /> : null}
    </a>
  );
}

function WorkLinks({ route }: { route: Route }) {
  const crew = useCrewFlag();
  const shared = useSharedNeeds();
  const repo = (route.name === "crew" ? route.repo : null) ?? shared?.project;
  const scope = repo ? { repo } : {};
  const inCrew = (route.name === "crew" && route.tab !== "inbox") || route.name === "gate";
  return (
    <>
      {crew ? <NavRow label="Crew" icon={<Users size={16} aria-hidden />} route={{ name: "crew", tab: "team", ...scope }} current={false} /> : null}
      {crew && inCrew ? (
        <div className="sidebar-ws-list">
          <NavRow label="Team" icon={null} route={{ name: "crew", tab: "team", ...scope }} current={route.name === "crew" && route.tab === "team"} />
          <NavRow label="Activity" icon={null} route={{ name: "crew", tab: "activity", ...scope }} current={route.name === "gate" || (route.name === "crew" && route.tab === "activity")} />
        </div>
      ) : null}
      <NavRow label="Reviews" icon={<GitPullRequest size={16} aria-hidden />} route={{ name: "pulls" }} current={route.name === "pulls"} />
      <IssuesNav current={route.name === "issues"} />
      <NavRow label="Scheduled" icon={<Clock size={16} aria-hidden />} route={{ name: "tasks" }} current={route.name === "tasks"} />
      <NavRow label="Plugins" icon={<Puzzle size={16} aria-hidden />} route={{ name: "plugins" }} current={route.name === "plugins"} />
    </>
  );
}

export function SidebarNav({ route, returnTo }: { route: Route; returnTo?: Route; ledger?: boolean }) {
  const work = ["crew", "gate", "pulls", "issues", "tasks", "plugins"].includes(route.name);
  const [open, setOpen] = useState(work);
  const canReturn = !["home", "new", "project", "thread"].includes(route.name);
  useEffect(() => {
    if (work) setOpen(true);
  }, [work, route.name]);
  return (
    <div className="sidebar-nav">
      <CrewNavRow route={route} />
      <DisclosureRow title={<><BriefcaseBusiness size={16} aria-hidden />Work</>} open={open} onOpenChange={setOpen} className="sidebar-ws-disclosure">
        <div className="sidebar-ws-list"><WorkLinks route={route} /></div>
      </DisclosureRow>
      {canReturn && returnTo ? <NavRow label="Back to Chat" icon={<ArrowLeft size={16} aria-hidden />} route={returnTo} current={false} /> : null}
    </div>
  );
}

/** Keep the expanded tree mounted and inert so its scroll and filters survive. */
export function SlimSidebar({ route }: { route: Route }) {
  const setPalette = useUi((state) => state.setPalette);
  return (
    <nav className="sidebar-slim" aria-label="Chat shortcuts">
      <SidebarTopBar route={route} onQuickJump={() => setPalette("root")} />
      <CrewNavRow route={route} compact />
      <NavRow label="Settings" icon={<Settings size={16} aria-hidden />} route={{ name: "settings", section: null }} current={route.name === "settings"} />
    </nav>
  );
}

export function SidebarProjectsHeader({
  activeOnly,
  onActiveOnlyChange,
  onAddProject,
  filterSlot,
}: {
  activeOnly: boolean;
  onActiveOnlyChange: (activeOnly: boolean) => void;
  onAddProject: () => void;
  filterSlot: ReactNode;
}) {
  return (
    <div className="side-label sidebar-proj-hd">
      {filterSlot}
      <span className="side-label-tools sidebar-proj-ctrls">
        <button type="button" className="sidebar-hd-ic" aria-label="Active chats only"
          aria-pressed={activeOnly} title={activeOnly ? "Show all chats" : "Show active chats only"}
          onClick={() => onActiveOnlyChange(!activeOnly)}>
          <Activity size={14} aria-hidden />
        </button>
        <NativeButton variant="ghost" size="sm" className="icon-btn" aria-label="Add project"
          title="Add project" onClick={onAddProject} icon={<Plus size={14} aria-hidden />} />
      </span>
    </div>
  );
}

export function SidebarFoot({ route }: { route: Route }) {
  const account = useSignedInAccount();
  const accountAvailable = useAccountAvailable();
  const layout = useLayoutWidth();
  // Signed in, the footer shows the avatar, the sync status and the gear. In a narrow window the status
  // is one icon in the title bar and the footer keeps its plain Settings row.
  const synced = account !== null && layout !== "small" && layout !== "phone";
  const current = route.name === "settings" && route.section !== "account";
  return (
    <div className="sidebar-foot">
      <UndoNotice />
      <NavRow label="Archived chats" icon={<Archive size={16} aria-hidden />} route={{ name: "archive" }} current={route.name === "archive"} />
      <UpdatePill />
      {synced ? (
        <SyncFooter view={account.view} reload={account.reload} settingsCurrent={current} />
      ) : (
        <div className="sidebar-foot-row">
          {accountAvailable && <NavRow label="Account" icon={<CircleUserRound size={16} aria-hidden />} route={{ name: "settings", section: "account" }} current={route.name === "settings" && route.section === "account"} />}
          <NavRow label="Settings" icon={<Settings size={16} aria-hidden />} route={{ name: "settings", section: null }} current={current} />
        </div>
      )}
    </div>
  );
}
