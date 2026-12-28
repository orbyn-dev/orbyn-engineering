import { isMacClient } from "../../../lib/platform";
import { useLayoutWidth } from "../../../lib/useLayout";
import { Activity, Archive, Inbox, LayoutGrid, Plus, Search, Settings, SlidersHorizontal } from "lucide-react";
import { Suspense, lazy, useEffect, useMemo, useState, type CSSProperties, type ReactNode } from "react";
import type { Thread } from "../../../api/types";
import type { ProjectGroupingMode } from "../../../generated/ProjectGroupingMode";
import { deriveProjectIdentity } from "../../../product/projects/projectIdentity";
import { routeHref, type Route } from "../../../product/state/route";
import { SidebarRail } from "../../../product/shell/SidebarRail";
import { chordToAriaKeyShortcuts, commandShortcutLabel, formatShortcutChord } from "../../../product/shell/shortcutLabels";
import { FALLBACK_RULES, resolveActiveCommandChord, useShortcuts } from "../../../product/shell/shortcuts";
import { useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";
import { useWaitingThreadIds } from "../../../product/state/waitingThreads";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { DisclosureRow, NativeButton } from "../../../ui/native";
import { UpdatePill } from "../app-chrome/Updates";
import type { BotFaceShape, BotFaceStyle, BotState } from "../../crew";
import { SIDEBAR_TOOL_ROUTE_NAMES, SidebarCrewLink, SidebarWorkLinks } from "./contributions/sidebarWorkContributions";
import { undoLabel, undoLatest, useUndoNotice } from "./threadUndo";
import { getAccountSync, resolveConfiguredBotAvatarSafe, useCrewProfilesSafe, useCrewShell, type AccountSyncShell, type CrewShell } from "../crewShell";
import { deriveChiefState, isCrewSubagentThread, isNestedSubagentThread, useThreadBots } from "./threadBots";
import "./sidebarRedesign.css";

const LazyCrewNavRow = lazy(() => import("../../crew").then((module) => ({ default: module.CrewNavRow })));
const LazySidebarFootAccount = lazy(() =>
  import("../../account").then((module) => ({
    default: ({ current }: { current: boolean }) => (
      <SyncFootBody sync={{ SyncFooter: module.SyncFooter, useSignedInAccount: module.useSignedInAccount }} current={current} />
    ),
  })),
);

function SyncFootBody({ sync, current }: { sync: AccountSyncShell; current: boolean }) {
  const account = sync.useSignedInAccount();
  const layout = useLayoutWidth();
  const synced = account !== null && layout !== "small" && layout !== "phone";
  return synced ? (
    <sync.SyncFooter view={account.view} reload={account.reload} settingsCurrent={current} />
  ) : (
    <NavRow label="Settings" icon={<Settings size={16} aria-hidden />} route={{ name: "settings", section: null }} current={current} />
  );
}

function CrewInboxFallback({ route }: { route: Route }) {
  return (
    <a className="nav-row" href={routeHref({ name: "crew", tab: "inbox" })} aria-label="Inbox"
      aria-current={route.name === "crew" && route.tab === "inbox" ? "page" : undefined}>
      <Inbox size={16} aria-hidden />
      <span className="nav-row-label">Inbox</span>
    </a>
  );
}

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
  const mac = isMacClient(), rules = useShortcuts();
  const searchChord = resolveActiveCommandChord(rules ?? FALLBACK_RULES, "commandPalette.toggle");
  const searchLabel = searchChord ? formatShortcutChord(searchChord, mac) || null : null;
  const searchAria = searchChord ? chordToAriaKeyShortcuts(searchChord, mac) : undefined;
  const newChatLabel = commandShortcutLabel("chat.new", rules, mac);
  const focused = useWorkspace((state) => route.name === "thread" ? state.threads[route.id]?.project_id : null);
  const filter = useUi((state) => state.projectFilter);
  const projectId = route.name === "project" || route.name === "new"
    ? route.projectId : focused ?? (filter.length === 1 ? filter[0] ?? null : null);
  return (
    <div className="sidebar-actions sidebar-top">
      <button type="button" className="nav-row sidebar-search-trigger" onClick={onQuickJump}
        aria-label="Quick jump, search chats" title={searchLabel ? `Quick jump (${searchLabel})` : "Quick jump"} aria-keyshortcuts={searchAria}>
        <Search size={16} aria-hidden />
        <span className="nav-row-label">Quick jump</span>
        {searchLabel ? <kbd aria-hidden>{searchLabel}</kbd> : null}
      </button>
      <a className="nav-row sidebar-new-chat" href={routeHref({ name: "new", projectId })}
        title={newChatLabel ? `New chat (${newChatLabel})` : "New chat"}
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

export function SidebarNav({ route }: { route: Route }) {
  const crew = useConnection((state) => state.crewPreview);
  const inTools = (SIDEBAR_TOOL_ROUTE_NAMES as readonly string[]).includes(route.name);
  const [open, setOpen] = useState(inTools);
  useEffect(() => {
    if (inTools) setOpen(true);
  }, [inTools, route.name]);
  return (
    <div className="sidebar-nav" data-sidebar-mode="decluttered">
      {crew ? (
        <Suspense fallback={<CrewInboxFallback route={route} />}>
          <LazyCrewNavRow route={route} />
        </Suspense>
      ) : null}
      <SidebarCrewLink route={route} />
      <DisclosureRow
        title={<><LayoutGrid size={16} aria-hidden />Tools &amp; Apps</>}
        open={open}
        onOpenChange={setOpen}
        className="sidebar-ws-disclosure sidebar-tools-hub"
      >
        <div className="sidebar-ws-list" data-hub="tools-apps">
          <SidebarWorkLinks route={route} />
        </div>
      </DisclosureRow>
    </div>
  );
}

function SlimChiefFace({
  threadId,
  faceStyle,
  shape,
  color,
  state,
  lastRunState,
  activeRunId,
}: {
  threadId: string;
  faceStyle: BotFaceStyle;
  shape?: BotFaceShape;
  color?: string;
  state: BotState;
  lastRunState?: string | null;
  activeRunId?: string | null;
}) {
  const crew = useCrewShell();
  if (!crew) return null;
  return (
    <SlimChiefFaceBody
      crew={crew}
      threadId={threadId}
      faceStyle={faceStyle}
      shape={shape}
      color={color}
      state={state}
      lastRunState={lastRunState}
      activeRunId={activeRunId}
    />
  );
}

function SlimChiefFaceBody({
  crew,
  threadId,
  faceStyle,
  shape,
  color,
  state,
  lastRunState,
  activeRunId,
}: {
  crew: CrewShell;
  threadId: string;
  faceStyle: BotFaceStyle;
  shape?: BotFaceShape;
  color?: string;
  state: BotState;
  lastRunState?: string | null;
  activeRunId?: string | null;
}) {
  const reaction = crew.useBotStateReaction(threadId, state, { lastRunState, activeRunId });
  const BotFace = crew.BotFace;
  return (
    <BotFace
      role="chief_of_staff"
      faceStyle={faceStyle}
      shape={shape}
      color={color}
      phaseSeed={threadId}
      state={state}
      reaction={reaction}
      size={28}
      halo={false}
    />
  );
}

const RAIL_FALLBACK_LETTERS = "ABCDEFGHJKLMNPQRSTUVWXYZ";

function railMonogram(title: string, used: Set<string>): string {
  const words = title
    .replace(/[^\p{L}\p{N}\s]+/gu, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  const chars = [...words.join("")].map((c) => c.toUpperCase());
  const candidates: string[] = [];
  if (words.length >= 2) {
    const w0 = [...words[0]!][0]!;
    const w1 = [...words[1]!][0]!;
    candidates.push((w0 + w1).toUpperCase());
    if (words.length >= 3) candidates.push((w0 + [...words[2]!][0]!).toUpperCase());
  }
  if (chars.length >= 2) {
    for (let i = 1; i < chars.length; i += 1) {
      candidates.push(chars[0]! + chars[i]!);
    }
  }
  const head = chars[0] ?? "C";
  for (const letter of RAIL_FALLBACK_LETTERS) candidates.push(`${head}${letter}`);
  for (const candidate of candidates) {
    if (!used.has(candidate)) {
      used.add(candidate);
      return candidate;
    }
  }
  const fallback = `${head}X`;
  used.add(fallback);
  return fallback;
}

function railStatusTone(thread: Thread, terminalWaiting = false): "running" | "warn" | "danger" | null {
  if (terminalWaiting && thread.active_run?.state !== "awaiting_approval") return "warn";
  if (thread.active_run) return thread.active_run.state === "awaiting_approval" ? "warn" : "running";
  if (thread.lifecycle?.limit) return "warn";
  if (thread.last_run_state === "failed") return "danger";
  return null;
}

/** Keep the expanded tree mounted and inert so its scroll and filters survive. */
export function SlimSidebar({ route }: { route: Route }) {
  const setPalette = useUi((state) => state.setPalette);
  const projectFilter = useUi((state) => state.projectFilter);
  const threads = useWorkspace((state) => state.threads);
  const visibleProjects = useVisibleProjects();
  const waitingTerminals = useWaitingThreadIds();
  const crewPreview = useConnection((state) => state.crewPreview);
  const globalProfile = useCrewProfilesSafe((state) => state.global);
  const projectProfiles = useCrewProfilesSafe((state) => state.projects);
  const scoped = useMemo(() => {
    const visible = new Set((visibleProjects ?? []).map((project) => project.id));
    const byProject = Object.values(threads).filter((thread) => visible.has(thread.project_id) && (!projectFilter.length || projectFilter.includes(thread.project_id)));
    const known = new Set(byProject.map((thread) => thread.id));
    return byProject.filter((thread) => !thread.lifecycle?.archived_at && thread.lifecycle?.relation !== "side" && thread.lifecycle?.relation !== "side_chat" && !isNestedSubagentThread(thread, known) && !isCrewSubagentThread(thread));
  }, [threads, visibleProjects, projectFilter]);
  const byThread = useThreadBots(scoped, crewPreview).byThread;
  const recent = useMemo(() => [...scoped].sort((a, b) => b.updated_at.localeCompare(a.updated_at)).slice(0, 4), [scoped]);
  const projectColors = useMemo(
    () => new Map((visibleProjects ?? []).map((project) => [project.id, deriveProjectIdentity(project.name).color])),
    [visibleProjects],
  );
  const usedMonograms = new Set<string>();
  const activeId = route.name === "thread" ? route.id : null;
  return (
    <nav className="sidebar-slim" aria-label="Chat shortcuts">
      <SidebarTopBar route={route} onQuickJump={() => setPalette("root")} />
      <span className="sidebar-rail-sep" aria-hidden />
      <div className="sidebar-rail-bots">
        {recent.map((thread) => {
          const bots = byThread.get(thread.id) ?? [];
          const chiefAvatar = resolveConfiguredBotAvatarSafe(globalProfile, projectProfiles[thread.project_id], "chief_of_staff");
          const state = deriveChiefState(thread, bots);
          const monogram = railMonogram(thread.title, usedMonograms);
          const tone = railStatusTone(thread, waitingTerminals.has(thread.id));
          const projectColor = projectColors.get(thread.project_id);
          return (
            <a key={thread.id} className="sidebar-rail-face" href={routeHref({ name: "thread", id: thread.id })}
              aria-label={thread.title}
              title={thread.title}
              aria-current={thread.id === activeId ? "page" : undefined}
              style={projectColor ? ({ "--rail-project-tint": `var(--project-color-${projectColor})` } as CSSProperties) : undefined}>
              <SlimChiefFace
                threadId={thread.id}
                faceStyle={chiefAvatar.faceStyle}
                shape={chiefAvatar.silhouetteShape}
                color={chiefAvatar.colorHex}
                state={state}
                lastRunState={thread.last_run_state}
                activeRunId={thread.active_run?.id ?? null}
              />
              <span className="sidebar-rail-badge" aria-hidden="true">{monogram}</span>
              {tone ? <span className={`sidebar-rail-status tone-${tone}`} aria-hidden="true" /> : null}
            </a>
          );
        })}
      </div>
      <span className="grow" />
      <NavRow label="Settings" icon={<Settings size={16} aria-hidden />} route={{ name: "settings", section: null }} current={route.name === "settings"} />
    </nav>
  );
}

const CHAT_LIST_OPTIONS = [
  { value: true, label: "By project" },
  { value: false, label: "Conversation list" },
] as const;

const GROUPING_OPTIONS: readonly { value: ProjectGroupingMode; label: string }[] = [
  { value: "repository", label: "Repository" },
  { value: "repository_path", label: "Repository path" },
  { value: "separate", label: "Separate" },
];

const SORT_OPTIONS = [
  { value: "updated_at", label: "Last user message" },
  { value: "created_at", label: "Created" },
] as const;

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
  const projectFolders = useUi((state) => state.projectFolders);
  const ledger = useUi((state) => state.workspaceLayout === "ledger");
  const projectGrouping = useUi((state) => state.projectGrouping);
  const projectSort = useUi((state) => state.projectSort);
  const threadSort = useUi((state) => state.threadSort);
  const multilineRows = useUi((state) => state.multilineRows);
  const setPrefs = useUi((state) => state.setPrefs);
  const [displayAnchor, setDisplayAnchor] = useState<{ x: number; y: number; trigger?: HTMLElement } | null>(null);

  const groupingLabel = GROUPING_OPTIONS.find((option) => option.value === projectGrouping)?.label;
  const projectSortLabel = SORT_OPTIONS.find((option) => option.value === projectSort)?.label;
  const threadSortLabel = SORT_OPTIONS.find((option) => option.value === threadSort)?.label;
  const showFolderControls = projectFolders && !ledger;

  const displayItems: MenuItem[] = [
    ...(!ledger
      ? CHAT_LIST_OPTIONS.map((option, index) => ({
          ...(index === 0 ? { heading: "Chat list" } : {}),
          label: option.label,
          keepOpen: true,
          radio: true,
          selected: projectFolders === option.value,
          onSelect: () => setPrefs({ projectFolders: option.value }),
        }))
      : []),
    ...(showFolderControls
      ? [
          {
            label: "Project grouping",
            separatorBefore: true,
            value: groupingLabel,
            children: GROUPING_OPTIONS.map((option) => ({
              label: option.label,
              keepOpen: true,
              radio: true,
              selected: projectGrouping === option.value,
              onSelect: () => setPrefs({ projectGrouping: option.value }),
            })),
          },
          {
            label: "Project order",
            value: projectSortLabel,
            children: SORT_OPTIONS.map((option) => ({
              label: option.label,
              keepOpen: true,
              radio: true,
              selected: projectSort === option.value,
              onSelect: () => setPrefs({ projectSort: option.value }),
            })),
          },
        ]
      : []),
    ...(!ledger
      ? [
          {
            label: "Chat order",
            separatorBefore: !showFolderControls,
            value: threadSortLabel,
            children: SORT_OPTIONS.map((option) => ({
              label: option.label,
              keepOpen: true,
              radio: true,
              selected: threadSort === option.value,
              onSelect: () => setPrefs({ threadSort: option.value }),
            })),
          },
        ]
      : []),
    {
      label: "Wrap long chat titles",
      title: "Show full chat titles across multiple lines in the sidebar.",
      separatorBefore: true,
      keepOpen: true,
      selected: multilineRows,
      onSelect: () => setPrefs({ multilineRows: !multilineRows }),
    },
  ];

  return (
    <div className="side-label sidebar-proj-hd">
      {filterSlot}
      <span className="side-label-tools sidebar-proj-ctrls">
        <NativeButton
          variant="ghost"
          size="sm"
          className="icon-btn"
          aria-label="Active chats only"
          aria-pressed={activeOnly}
          title={activeOnly ? "Show all chats" : "Show active chats only"}
          onClick={() => onActiveOnlyChange(!activeOnly)}
          icon={<Activity size={14} aria-hidden />}
        />
        <NativeButton
          variant="ghost"
          size="sm"
          className="icon-btn"
          aria-label="Sidebar display options"
          aria-haspopup="menu"
          aria-expanded={displayAnchor !== null}
          title="Display & sort"
          onClick={(event) => {
            if (displayAnchor) {
              setDisplayAnchor(null);
              return;
            }
            const rect = event.currentTarget.getBoundingClientRect();
            setDisplayAnchor({ x: rect.left, y: rect.bottom + 4, trigger: event.currentTarget });
          }}
          icon={<SlidersHorizontal size={14} aria-hidden />}
        />
        <NativeButton variant="ghost" size="sm" className="icon-btn" aria-label="Add project"
          title="Add project" onClick={onAddProject} icon={<Plus size={14} aria-hidden />} />
      </span>
      <Presence>
        {displayAnchor ? (
          <Menu
            x={displayAnchor.x}
            y={displayAnchor.y}
            trigger={displayAnchor.trigger}
            label="Sidebar display options"
            items={displayItems}
            onClose={() => setDisplayAnchor(null)}
          />
        ) : null}
      </Presence>
    </div>
  );
}

export function SidebarFoot({ route }: { route: Route }) {
  const current = route.name === "settings" && route.section !== "account";
  const sync = getAccountSync();
  const visibleProjects = useVisibleProjects();
  const hasProjects = (visibleProjects?.length ?? 0) > 0;
  return (
    <div className="sidebar-foot">
      <UndoNotice />
      {hasProjects ? (
        <NavRow label="Archived chats" icon={<Archive size={16} aria-hidden />} route={{ name: "archive" }} current={route.name === "archive"} />
      ) : null}
      <UpdatePill />
      {sync ? (
        <SyncFootBody sync={sync} current={current} />
      ) : (
        <Suspense fallback={<NavRow label="Settings" icon={<Settings size={16} aria-hidden />} route={{ name: "settings", section: null }} current={current} />}>
          <LazySidebarFootAccount current={current} />
        </Suspense>
      )}
    </div>
  );
}
