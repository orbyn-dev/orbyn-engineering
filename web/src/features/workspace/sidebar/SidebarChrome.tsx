import { SyncFooter, useAccountAvailable, useSignedInAccount } from "../../account";
import { useLayoutWidth } from "../../../lib/useLayout";
import { Activity, Archive, ArrowLeft, BriefcaseBusiness, CircleUserRound, Plus, Search, Settings } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { routeHref, type Route } from "../../../product/state/route";
import { SidebarRail } from "../../../product/shell/SidebarRail";
import { useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { DisclosureRow, NativeButton } from "../../../ui/native";
import { UpdatePill } from "../app-chrome/Updates";
import { BotFace, CrewNavRow, resolveConfiguredFaceStyle, useCrewProfiles } from "../../crew";
import { SidebarWorkLinks } from "./contributions/sidebarWorkContributions";
import { undoLabel, undoLatest, useUndoNotice } from "./threadUndo";
import { deriveChiefState, isCrewSubagentThread, isNestedSubagentThread, useThreadBots } from "./threadBots";
import "./sidebarRedesign.css";

export { SidebarRail };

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
    <div className="sidebar-actions sidebar-top">
      <button type="button" className="nav-row sidebar-search-trigger" onClick={onQuickJump}
        aria-label="Search chats" title={isMac ? "Search chats (⌘K)" : "Search chats (Ctrl+K)"} aria-keyshortcuts={isMac ? "Meta+K" : "Control+K"}>
        <Search size={16} aria-hidden />
        <span className="nav-row-label">Search</span>
        <kbd aria-hidden>{isMac ? "⌘K" : "Ctrl K"}</kbd>
      </button>
      <a className="nav-row sidebar-new-chat" href={routeHref({ name: "new", projectId })}
        title={isMac ? "New chat (⌘N)" : "New chat (Ctrl+N)"}
        aria-label="New chat"
        aria-current={route.name === "new" || route.name === "home" ? "page" : undefined}>
        <Plus size={16} aria-hidden />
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
    </a>
  );
}

export function SidebarNav({ route, returnTo }: { route: Route; returnTo?: Route; ledger?: boolean }) {
  const work = ["crew", "gate", "pulls", "issues", "tasks", "plugins", "usage", "skills", "memory", "security-review"].includes(route.name);
  const [open, setOpen] = useState(work);
  const canReturn = !["home", "new", "project", "thread"].includes(route.name);
  const returnLabel = returnTo?.name === "project" ? "Back to project" : "Back to Chat";
  useEffect(() => {
    if (work) setOpen(true);
  }, [work, route.name]);
  return (
    <div className="sidebar-nav">
      <CrewNavRow route={route} />
      <DisclosureRow title={<><BriefcaseBusiness size={16} aria-hidden />Work</>} open={open} onOpenChange={setOpen} className="sidebar-ws-disclosure">
        <div className="sidebar-ws-list"><SidebarWorkLinks route={route} /></div>
      </DisclosureRow>
      {canReturn && returnTo ? <NavRow label={returnLabel} icon={<ArrowLeft size={16} aria-hidden />} route={returnTo} current={false} /> : null}
    </div>
  );
}

/** Keep the expanded tree mounted and inert so its scroll and filters survive. */
export function SlimSidebar({ route }: { route: Route }) {
  const setPalette = useUi((state) => state.setPalette);
  const projectFilter = useUi((state) => state.projectFilter);
  const threads = useWorkspace((state) => state.threads);
  const visibleProjects = useVisibleProjects();
  const crewPreview = useConnection((state) => state.crewPreview);
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfiles = useCrewProfiles((state) => state.projects);
  const scoped = useMemo(() => {
    const visible = new Set((visibleProjects ?? []).map((project) => project.id));
    const byProject = Object.values(threads).filter((thread) => visible.has(thread.project_id) && (!projectFilter.length || projectFilter.includes(thread.project_id)));
    const known = new Set(byProject.map((thread) => thread.id));
    return byProject.filter((thread) => !thread.lifecycle?.archived_at && thread.lifecycle?.relation !== "side" && !isNestedSubagentThread(thread, known) && !isCrewSubagentThread(thread));
  }, [threads, visibleProjects, projectFilter]);
  const byThread = useThreadBots(scoped, crewPreview).byThread;
  const recent = useMemo(() => [...scoped].sort((a, b) => b.updated_at.localeCompare(a.updated_at)).slice(0, 4), [scoped]);
  const activeId = route.name === "thread" ? route.id : null;
  return (
    <nav className="sidebar-slim" aria-label="Chat shortcuts">
      <SidebarTopBar route={route} onQuickJump={() => setPalette("root")} />
      <span className="sidebar-rail-sep" aria-hidden />
      <div className="sidebar-rail-bots">
        {recent.map((thread) => {
          const bots = byThread.get(thread.id) ?? [];
          const primary = bots.find((bot) => bot.state === "working" || bot.state === "waiting" || bot.state === "failed") ?? bots[0];
          const role = primary?.role ?? "chief_of_staff";
          const faceStyle = primary?.faceStyle ?? resolveConfiguredFaceStyle(globalProfile, projectProfiles[thread.project_id], role, primary?.id);
          const state = primary?.state ?? deriveChiefState(thread, bots);
          return (
            <a key={thread.id} className="sidebar-rail-face" href={routeHref({ name: "thread", id: thread.id })}
              aria-label={thread.title}
              title={primary ? `${primary.name} · ${primary.statusLabel}` : thread.title}
              aria-current={thread.id === activeId ? "page" : undefined}>
              <BotFace role={role} faceStyle={faceStyle} state={state} size={28} halo={false} color={primary?.color} />
            </a>
          );
        })}
      </div>
      <span className="grow" />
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
