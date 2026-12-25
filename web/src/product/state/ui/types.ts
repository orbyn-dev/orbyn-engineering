import type { ThemeColors } from "../../../styles/themes";
import type { BotFaceStyle } from "../../../generated/BotFaceStyle";
import type { ProjectGroupingMode } from "../../../generated/ProjectGroupingMode";

export type ThemeChoice = "system" | "light" | "dark";
/** How the workspace is arranged: by project, by what needs you, or as one reading column. */
/** What a toast leads with: a thread needs you, finished or failed, or a copy was made. Others are text only. */
export type ToastKind = "needs" | "done" | "failed" | "copied";
/** A button on a toast, such as View. Using it closes the toast. */
export interface ToastAction { label: string; run(): void }
/** A toast that is still working shows a spinner and has no timer; the caller dismisses it. */
export interface ToastOptions { busy?: boolean; /** How long it stays, for a message with more to read. */ durationMs?: number }

/** A Snap Shot shortcut chord (docs/snapshots.md): one key with at least one modifier. `mod` is Cmd on macOS, Ctrl on Windows. */
export interface SnapShotShortcutPref { kind: "chord"; key: string; mod: boolean; shift: boolean; alt: boolean; ctrl: boolean }

export type SnapShotSound = "soft-pop" | "camera-shutter";

export type LayoutChoice = "console" | "ledger" | "reading";
export const LAYOUT_CHOICES: readonly LayoutChoice[] = ["console", "ledger", "reading"];
/** The panel's own surfaces. A file opened from the left bar is a tab too (`FileTabId`). */
export type BuiltinTab =
  | "diff"
  | "terminal"
  | "browser"
  | "review"
  | "activity"
  | "tools"
  | "crew"
  | "devices";
/** A file tab's id: `file:` and an encoded target (see `features/panels/files/fileTab.ts`). */
export type FileTabId = `file:${string}`;
/** A Crew bot session tab's id: `bot:` and the bot's id. */
export type BotTab = `bot:${string}`;
/** The thread-scoped session panel tab, opened from the thread header while Crew Preview is on. */
export type SessionTab = "session-panel";
export const SESSION_TAB: SessionTab = "session-panel";
export type RightTab = BuiltinTab | FileTabId | BotTab | SessionTab;
/** The panel's surfaces in their default order, the launcher's order: primary tabs first, then secondary tabs. */
export const RIGHT_TAB_IDS: readonly BuiltinTab[] = [
  "diff", "terminal", "browser", "review", "activity", "tools", "crew", "devices",
];

export const isFileTab = (id: unknown): id is FileTabId => typeof id === "string" && id.length > 5 && id.startsWith("file:");
export const isBotTab = (id: unknown): id is BotTab => typeof id === "string" && id.length > 4 && id.startsWith("bot:");
export const botTabId = (botId: string): BotTab => `bot:${botId}`;
export const parseBotTab = (id: string): string | null => (isBotTab(id) ? id.slice(4) : null);
export const isSessionTab = (id: unknown): id is SessionTab => id === SESSION_TAB;
export const isDynamicTab = (id: unknown): id is FileTabId | BotTab | SessionTab => isFileTab(id) || isBotTab(id) || isSessionTab(id);
export const isPanelTab = (id: unknown): id is RightTab => isDynamicTab(id) || RIGHT_TAB_IDS.includes(id as BuiltinTab);

/**
 * A saved order or closed set may be stale: unknown, removed, and repeated ids go (a Files tab saved before the
 * left-bar explorer, or removed surfaces, go with them), and missing surfaces return at the end, closed. A dynamic
 * tab (file or bot) in the order is open: only a surface of the panel's own is ever "closed", a closed dynamic tab
 * is simply gone.
 */
export function cleanTabs(order: unknown, closed: unknown): { order: RightTab[]; closed: BuiltinTab[] } {
  const valid = (list: unknown): RightTab[] =>
    (Array.isArray(list) ? list : []).filter((id, at, all): id is RightTab => isPanelTab(id) && all.indexOf(id) === at);
  const saved = valid(order);
  const shut = valid(closed).filter((id): id is BuiltinTab => !isDynamicTab(id));
  // Every tab starts closed, so a thread's side panel starts with none; a saved row from before a tab existed has not seen it, so it starts closed too.
  for (const id of RIGHT_TAB_IDS) if (!saved.includes(id) && !shut.includes(id)) shut.push(id);
  const merged = [...saved];
  for (const id of RIGHT_TAB_IDS) if (!merged.includes(id)) merged.push(id);
  return { order: merged, closed: shut };
}
export type LeftBarView = "threads" | "files";
/** The order with `tab` in it: a dynamic tab not yet open joins the end. */
export const withTab = (order: readonly RightTab[], tab: RightTab): RightTab[] => (order.includes(tab) ? [...order] : [...order, tab]);

/** The default order: the panel's own surfaces as listed, then the open dynamic tabs as they were. */
export const defaultOrder = (order: readonly RightTab[]): RightTab[] => [...RIGHT_TAB_IDS, ...order.filter(isDynamicTab)];

/** Per-person Devices state: the open per-device tabs, the last device, the person's labels and one floating window. */
export interface DevicesPrefs {
  /** Device ids the person opened, in tab order. Ids come only from the service list. */
  open: string[];
  /** The last device shown; the launcher opens it again. */
  active: string | null;
  /** The person's own tab label, by device id. An empty map means every tab keeps the device name. */
  names: Record<string, string>;
  /** The one device floating over the chat, with its last place and width. */
  float: { id: string; x: number; y: number; width: number } | null;
}

export type ContextTab = RightTab;
export interface ThreadNavigationOrigin { threadId: string; cwd: string }

export interface Prefs {
  theme: ThemeChoice;
  /** The surface panel, one choice for every thread. It opens only when asked, or for
   * something the person triggered (a diff, file or pull request chip), at any width. */
  panelOpen: boolean;
  /** The surface showing; null when none is. */
  panelTab: RightTab | null;
  /** The tab row's order for this thread. */
  panelTabOrder: RightTab[];
  /** Surfaces closed in this thread's tab row; the "+" brings them back. */
  panelTabsClosed: BuiltinTab[];
  /** Panel and hero motion in ms, 0 to 400. 0 is off; the default is the --m-slow token. */
  panelAnimationMs: number;
  /** The terminal drawer under the conversation. */
  terminalOpen: boolean;
  panelMaximized: boolean;
  /** The panel's width for this thread; null follows the window. */
  panelWidth: number | null;
  /** The side chat the panel shows. */
  sideChat: string | null;
  /** Devices tabs, labels, last device and float (per-person UI state, never a service route). */
  devices: DevicesPrefs;
  /** The current thread's layout is the fields above; others wait here. */
  layouts: Record<string, ThreadLayout>;
  layoutKey: string;
  sidebarCollapsed: boolean;
  sidebarWidth: number;
  /** True once the person has chosen a sidebar width of their own, even if it matches the default. */
  sidebarWidthCustom: boolean;
  /** Sidebar groups the viewer has opened or closed. */
  groups: Record<string, boolean>;
  /** The left bar's view: the thread list or the file explorer. Remembered for each person. */
  leftBarView: LeftBarView;
  /** Explorer rows the viewer opened (true) or folded (false); a row not here follows its default. */
  explorerOpen: Record<string, boolean>;
  /** Projects the thread list is limited to; empty is all. */
  projectFilter: string[];
  /** Folders the active list by project. */
  projectFolders: boolean;
  /** How folders combine registered checkouts; separate keeps one per project. */
  projectGrouping: ProjectGroupingMode;
  /** A grouping recipe override for one physical project, by project ID. */
  projectGroupingOverrides: Record<string, ProjectGroupingMode>;
  /** Lets folder rows wrap their title. */
  multilineRows: boolean;
  threadSort: "updated_at" | "created_at";
  projectSort: "updated_at" | "created_at";
  effortDisplay: "label" | "bars";
  preferredEditor: string | null;
  /** TeX in rendered Markdown, off unless asked for. */
  mathRendering: boolean;
  chatWidth: "comfortable" | "wide" | "full";
  workspaceLayout: LayoutChoice;
  /** Wraps long lines in code and diffs. */
  wordWrap: boolean;
  timestampFormat: "locale" | "12-hour" | "24-hour";
  sendShortcut: "enter" | "mod-enter-multiline" | "mod-enter";
  followUpBehavior: "queue" | "steer";
  diffLayout: "stacked" | "split";
  previewSearchEngine: string;
  /** The Custom engine's address, with %s where the words go. Only a valid one is kept, and it stays when a built-in engine is chosen. */
  previewSearchAddress: string;
  /** Opens Changes after a large turn. */
  proactivePanels: boolean;
  recentUrls: string[];
  /** Where a link in a thread opens. */
  linkTarget: "system" | "in-app";
  /** Floats the page when an agent opens one and the Browser panel isn't showing. */
  autoFloatPreview: boolean;
  diffFilesCollapsed: boolean;
  diffIgnoreWhitespace: boolean;
  diffHideTests: boolean;
  /** Wraps long lines in the Changes panel; on unless View options says otherwise. */
  diffWrapLines: boolean;
  /** A Markdown file in Changes shows as the reader will see it, not as source. Remembered for the type. */
  diffMarkdownRendered: boolean;
  /** A named palette over the base theme, for each scheme. */
  lightPreset: string | null;
  darkPreset: string | null;
  /** Colours the person set themselves, which win over any preset. */
  customColors: ThemeColors;
  typography: Typography;
  contrast: "normal" | "more";
  fontSmoothing: boolean;
  /** Keeps checkout and branch under the composer after the first send. */
  persistentComposerContext: boolean;
  /** Lists skills in the `/` menu as well as under `$`. */
  skillsInSlashMenu: boolean;
  /** The circle in the composer showing how full the context is. */
  contextMeter: boolean;
  /** Saved prompts by thread, newest first. */
  stashes: Record<string, StashedPrompt[]>;
  threadNotifications: boolean;
  /** A short tone for the same events, with or without the system alert. */
  threadSound: boolean;
  inAppNotifications: boolean;
  /** Tells you when a scheduled task's run finishes or fails. The service keeps no such setting, so it lives here. */
  taskRunNotifications: boolean;
  /** Tells you when a Crew item first needs you, once per wait (KC10). Client-only, like the row above. */
  crewNotifications: boolean;
  /** Per-trigger switches under Device notifications (`crewNotifications`), all on by default (KC10). */
  crewNotificationTriggers: CrewNotificationTriggers;
  /** Calm GPU-composited micro-animations on Crew bot faces; respects prefers-reduced-motion. */
  botAnimations: boolean;
  /** Motion level the Crew setting asks for; `off` also turns `botAnimations` off. */
  botAnimMode: "subtle" | "expressive" | "off";
  /** Default Baby-Founder avatar style family for Crew bot faces. */
  botFaceStyle: BotFaceStyle;
  confirmUnpin: boolean;
  confirmArchive: boolean;
  confirmDelete: boolean;
  /** The last choice, which new threads start from. */
  lastModel: { engine: string; model: string | null; effort: string | null } | null;
  /** The project the unsent draft belongs to, so its row opens it there. */
  draftProject: string | null;
  /** Pull request links open in the panel instead of on the host. */
  pullLinksInApp: boolean;
  /** Thread details rows turned off. */
  detailsHidden: string[];
  /** Moves working threads, and ones waiting on delegated work, to their own shelf. */
  workingSection: boolean;
  /** Provider updates already dismissed, as `engine:version`. */
  /** The environment theme's `set_at` this viewer last applied; 0 is never. */
  environmentThemeAppliedAt: number;
  /** How the sidebar marks this environment's build: channel artwork, a version pill or nothing. */
  environmentIdentification: EnvironmentIdentification;
  /** The welcome steps were finished or skipped on this device. */
  welcomeDone: boolean;
  /** The agent history step ended in an import with nothing left behind; skipping it never sets this. */
  welcomeHistoryDone: boolean;
  /** Quick launcher global shortcut (Pass 514), kept with client settings. */
  quickLauncherShortcut: SnapShotShortcutPref;
  /** Snap Shot (K49, docs/snapshots.md), with the rest of the client settings. */
  snapshotEnabled: boolean;
  snapshotShortcut: SnapShotShortcutPref;
  snapshotIncludeAccessibility: boolean;
  snapshotPlaySound: boolean;
  snapshotSound: SnapShotSound;
  snapshotFlash: boolean;
  snapshotAnimations: boolean;
  snapshotExcludedApps: string[];
  language: string;
  launchAtLogin: boolean;
  pointAndChatTipDismissed: boolean;
  spendCaps: SpendCapsPrefs;
  customMcpServers: CustomMcpServerPref[];
  botCustomizations: Record<string, BotEditorPrefs>;
}

export interface SpendCapsPrefs { dailyCapUsd: number | null; monthlyCapUsd: number | null; alertAtPercent: number; pauseCrewAtLimit: boolean }
export interface CustomMcpEnvEntry { key: string; valueRef: string }
export interface CustomMcpServerPref { id: string; name: string; transport: "stdio" | "http"; command?: string; url?: string; env: CustomMcpEnvEntry[]; enabled: boolean }
export type BotPermissionMode = "inherit" | "supervised" | "auto_edits" | "auto" | "full_access";
export interface BotEditorPrefs { systemInstructions: string; voiceName: string; voiceSpeed: number; voiceLanguage: string; permissionMode: BotPermissionMode; attachedRoutines: string[] }

export type EnvironmentIdentification = "artwork" | "pill" | "none";

export interface CrewNotificationTriggers {
  questions: boolean;
  approvals: boolean;
  blockedMerges: boolean;
  failingWatch: boolean;
  dailyDigest: boolean;
}

export interface Typography {
  uiFont: string;
  /** Interface size in px; everything scales from it. */
  uiSize: number;
  chatSize: number;
  codeFont: string;
  codeSize: number;
  terminalSize: number;
}

export interface StashedPrompt {
  id: string;
  text: string;
  at: string;
}

/** What each thread remembers of its layout. Drafts share the `draft` key until sent. */
export interface ThreadLayout {
  panelTab: RightTab | null;
  panelTabOrder: RightTab[];
  panelTabsClosed: BuiltinTab[];
  terminalOpen: boolean;
  panelMaximized: boolean;
  panelWidth: number | null;
  sideChat: string | null;
}

export const DRAFT_LAYOUT = "draft";
export type PaletteStart = "root" | "add-project" | "add-draft-project" | "add-project-url" | "add-project-new" | "files" | "search";

export const DEFAULT_SIDEBAR_WIDTH = 224;
