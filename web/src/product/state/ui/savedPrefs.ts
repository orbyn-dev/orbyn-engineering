import { canonicalFileTab } from "./fileTab";
import type { BotFaceStyle } from "../../../generated/BotFaceStyle";
import { recentPages } from "../../../lib/historyUrl";
import { readJson, writeJson } from "../../../lib/storage";
import {
  DEFAULT_SIDEBAR_WIDTH,
  LAYOUT_CHOICES,
  cleanTabs,
  isPanelTab,
  type BotEditorPrefs,
  type BotPermissionMode,
  type CrewNotificationTriggers,
  type CustomMcpServerPref,
  type DevicesPrefs,
  type LayoutChoice,
  type Prefs,
  type SpendCapsPrefs,
  type ThreadLayout,
} from "./types";
import { PREFS_KEY, defaults } from "./defaults";

const MIGRATED_KEY = "orbyn.prefs.migrated";
const SHORTCUT_SPLIT_MIGRATED_KEY = "orbyn.prefs.shortcutSplit.v1";
const OLD_SIDEBAR_WIDTH = 208;
/** Hidden and ordered models moved from browser-local UI state to the service's hidden_models and model_order preferences. */
export const LEGACY_MODEL_PREFS_KEY = "orbyn.prefs.legacyModelVisibility";

export interface LegacyModelPrefs {
  hidden: string[];
  order: string[];
}

const modelKeys = (value: unknown): string[] =>
  Array.isArray(value)
    ? [...new Set(value.filter((entry): entry is string => typeof entry === "string" && entry.length > 0))]
    : [];

export function pendingLegacyModelPrefs(): LegacyModelPrefs | null {
  const stored = readJson<unknown>(LEGACY_MODEL_PREFS_KEY);
  if (!isPlainObject(stored)) return null;
  const hidden = modelKeys(stored.hidden);
  const order = modelKeys(stored.order);
  return hidden.length > 0 || order.length > 0 ? { hidden, order } : null;
}

export function clearLegacyModelPrefs(): void {
  try {
    localStorage.removeItem(LEGACY_MODEL_PREFS_KEY);
  } catch {
    // Storage may be unavailable; the next load simply repeats the migration.
  }
}

function retainLegacyModelPrefs(raw: Partial<Prefs>): Partial<Prefs> {
  const record = raw as Partial<Prefs> & { modelHidden?: unknown; modelOrder?: unknown };
  if (!("modelHidden" in record) && !("modelOrder" in record)) return raw;
  const hidden = modelKeys(record.modelHidden);
  const order = modelKeys(record.modelOrder);
  if (hidden.length > 0 || order.length > 0) {
    const earlier = pendingLegacyModelPrefs();
    try {
      localStorage.setItem(LEGACY_MODEL_PREFS_KEY, JSON.stringify({
        hidden: [...new Set([...(earlier?.hidden ?? []), ...hidden])],
        order: earlier && earlier.order.length > 0 ? earlier.order : order,
      }));
    } catch {
      // Keep the original fields until a later load can stage them for the service.
      return raw;
    }
  }
  delete record.modelHidden;
  delete record.modelOrder;
  writeJson(PREFS_KEY, record);
  return record;
}

/** Set when this load's migration turned project folders on; the notice offers to undo it. */
export let foldersMigrated = false;

export const prefsOf = (state: Prefs & { desktopPanelOpen?: boolean | null }): Prefs => ({
  theme: state.theme,
  panelOpen: state.desktopPanelOpen ?? state.panelOpen,
  panelTab: state.panelTab,
  panelTabOrder: state.panelTabOrder,
  panelTabsClosed: state.panelTabsClosed,
  panelAnimationMs: state.panelAnimationMs,
  terminalOpen: state.terminalOpen,
  panelMaximized: state.panelMaximized,
  panelWidth: state.panelWidth,
  sideChat: state.sideChat,
  devices: state.devices,
  layouts: state.layouts,
  layoutKey: state.layoutKey,
  sidebarCollapsed: state.sidebarCollapsed,
  sidebarWidth: state.sidebarWidth,
  sidebarWidthCustom: state.sidebarWidthCustom,
  groups: state.groups,
  explorerOpen: state.explorerOpen,
  projectFilter: state.projectFilter,
  projectFolders: state.projectFolders,
  projectGrouping: state.projectGrouping,
  projectGroupingOverrides: state.projectGroupingOverrides,
  multilineRows: state.multilineRows,
  threadSort: state.threadSort,
  projectSort: state.projectSort,
  effortDisplay: state.effortDisplay,
  preferredEditor: state.preferredEditor,
  mathRendering: state.mathRendering,
  chatWidth: state.chatWidth,
  workspaceLayout: state.workspaceLayout,
  wordWrap: state.wordWrap,
  timestampFormat: state.timestampFormat,
  sendShortcut: state.sendShortcut,
  followUpBehavior: state.followUpBehavior,
  diffLayout: state.diffLayout,
  previewSearchEngine: state.previewSearchEngine,
  previewSearchAddress: state.previewSearchAddress,
  proactivePanels: state.proactivePanels,
  recentUrls: recentPages(state.recentUrls),
  linkTarget: state.linkTarget,
  diffFilesCollapsed: state.diffFilesCollapsed,
  diffIgnoreWhitespace: state.diffIgnoreWhitespace,
  diffHideTests: state.diffHideTests,
  diffWrapLines: state.diffWrapLines,
  diffMarkdownRendered: state.diffMarkdownRendered,
  lightPreset: state.lightPreset,
  darkPreset: state.darkPreset,
  customColors: state.customColors,
  typography: state.typography,
  contrast: state.contrast,
  fontSmoothing: state.fontSmoothing,
  persistentComposerContext: state.persistentComposerContext,
  skillsInSlashMenu: state.skillsInSlashMenu,
  contextMeter: state.contextMeter,
  stashes: state.stashes,
  threadNotifications: state.threadNotifications,
  threadSound: state.threadSound,
  inAppNotifications: state.inAppNotifications,
  taskRunNotifications: state.taskRunNotifications,
  crewNotifications: state.crewNotifications,
  crewNotificationTriggers: state.crewNotificationTriggers,
  botAnimations: state.botAnimations,
  botAnimMode: state.botAnimMode,
  botFaceStyle: state.botFaceStyle,
  confirmUnpin: state.confirmUnpin,
  confirmArchive: state.confirmArchive,
  confirmDelete: state.confirmDelete,
  lastModel: state.lastModel,
  // An unrelated save must not discard a failed model migration.
  ...("modelHidden" in state && { modelHidden: state.modelHidden }),
  ...("modelOrder" in state && { modelOrder: state.modelOrder }),
  draftProject: state.draftProject,
  pullLinksInApp: state.pullLinksInApp,
  detailsHidden: state.detailsHidden,
  workingSection: state.workingSection,
  environmentThemeAppliedAt: state.environmentThemeAppliedAt,
  environmentIdentification: state.environmentIdentification,
  welcomeDone: state.welcomeDone,
  welcomeHistoryDone: state.welcomeHistoryDone,
  quickLauncherShortcut: state.quickLauncherShortcut,
  snapshotEnabled: state.snapshotEnabled,
  snapshotShortcut: state.snapshotShortcut,
  snapshotIncludeAccessibility: state.snapshotIncludeAccessibility,
  snapshotPlaySound: state.snapshotPlaySound,
  snapshotSound: state.snapshotSound,
  snapshotFlash: state.snapshotFlash,
  snapshotAnimations: state.snapshotAnimations,
  snapshotExcludedApps: state.snapshotExcludedApps,
  language: state.language,
  launchAtLogin: state.launchAtLogin,
  pointAndChatTipDismissed: state.pointAndChatTipDismissed,
  spendCaps: state.spendCaps,
  customMcpServers: state.customMcpServers,
  botCustomizations: state.botCustomizations,
});

const isPlainObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/**
 * The frame's one-time migration: the previous default sidebar width (exactly 208) becomes
 * the current default and project folders turn on. It records itself under its own key, and only after the
 * migrated prefs were saved: a failed write leaves it to run again, without a notice.
 */
function migratePrefs(saved: Partial<Prefs>): Partial<Prefs> {
  try {
    if (localStorage.getItem(MIGRATED_KEY) === "1") return saved;
  } catch {
    return saved;
  }
  const next: Partial<Prefs> = { ...saved, projectFolders: true };
  if (saved.sidebarWidth === OLD_SIDEBAR_WIDTH) next.sidebarWidth = DEFAULT_SIDEBAR_WIDTH;
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify(next));
    localStorage.setItem(MIGRATED_KEY, "1");
  } catch {
    return saved;
  }
  // Only a previous explicit choice needs an undo. Partial first-run settings also live here.
  foldersMigrated = saved.projectFolders === false;
  return next;
}

const isChordObj = (value: unknown): value is Prefs["snapshotShortcut"] =>
  isPlainObject(value) && value.kind === "chord" && typeof value.key === "string";

const normalizeChordKey = (key: string): string => {
  const lower = key.toLowerCase();
  return key === " " || lower === "space" ? "space" : lower;
};

const chordsEqual = (a: unknown, b: Prefs["snapshotShortcut"]): boolean =>
  isChordObj(a)
  && normalizeChordKey(a.key) === normalizeChordKey(b.key)
  && (a.mod === true) === b.mod
  && (a.shift === true) === b.shift
  && (a.alt === true) === b.alt
  && (a.ctrl === true) === b.ctrl;

const LEGACY_QUICK_LAUNCHER_DEFAULT: Prefs["snapshotShortcut"] = {
  kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false,
};
const LEGACY_SNAPSHOT_DEFAULT: Prefs["snapshotShortcut"] = {
  kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false,
};

/**
 * One-time upgrade migration for the Point & Chat (`Alt+Space`) / Quick Launcher (`Mod+Shift+K`)
 * shortcut split. Migrates uncustomized legacy defaults while preserving custom chords and avoiding collisions.
 */
function migrateShortcutSplitPrefs(saved: Partial<Prefs>): Partial<Prefs> {
  // Profiles predating Quick Launcher can already use its new default for Point & Chat.
  // The original split could mark those profiles complete without saving a launcher chord.
  const snapUsesNewQl = chordsEqual(saved.snapshotShortcut, defaults.quickLauncherShortcut);
  const missingLauncher = !("quickLauncherShortcut" in saved) && snapUsesNewQl;
  let migrated: boolean;
  try {
    migrated = localStorage.getItem(SHORTCUT_SPLIT_MIGRATED_KEY) === "1";
    if (migrated && !missingLauncher) return saved;
  } catch {
    return saved;
  }
  const next: Partial<Prefs> = { ...saved };
  let changed = false;
  const qlWasLegacy = chordsEqual(saved.quickLauncherShortcut, LEGACY_QUICK_LAUNCHER_DEFAULT);
  const snapWasLegacy = chordsEqual(saved.snapshotShortcut, LEGACY_SNAPSHOT_DEFAULT);
  if (missingLauncher) {
    next.quickLauncherShortcut = { ...LEGACY_QUICK_LAUNCHER_DEFAULT };
    changed = true;
  } else if (qlWasLegacy && !snapUsesNewQl) {
    next.quickLauncherShortcut = { ...defaults.quickLauncherShortcut };
    changed = true;
  }
  const effectiveQl = next.quickLauncherShortcut ?? defaults.quickLauncherShortcut;
  if (snapWasLegacy && !chordsEqual(effectiveQl, defaults.snapshotShortcut)) {
    next.snapshotShortcut = { ...defaults.snapshotShortcut };
    changed = true;
    if (saved.snapshotEnabled === false) next.snapshotEnabled = true;
  }
  try {
    if (changed) localStorage.setItem(PREFS_KEY, JSON.stringify(next));
    if (!migrated) localStorage.setItem(SHORTCUT_SPLIT_MIGRATED_KEY, "1");
  } catch {
    return saved;
  }
  return next;
}

/** A saved tab row with its file tabs under today's ids. */
const canonicalList = (list: unknown) => (Array.isArray(list) ? list.map(canonicalFileTab) : list);

/** Each thread's saved layout may predate the tab fields or name the removed Pull requests tab. */
function cleanLayouts(layouts: unknown): Record<string, ThreadLayout> {
  if (!isPlainObject(layouts)) return {};
  return Object.fromEntries(
    Object.entries(layouts as Record<string, unknown>)
      // A damaged entry is dropped; the thread starts from the defaults.
      .filter((entry): entry is [string, ThreadLayout] => isPlainObject(entry[1]))
      .map(([key, layout]) => {
        const tabs = cleanTabs(canonicalList(layout.panelTabOrder), layout.panelTabsClosed);
        const rawPanelTab = isPanelTab(canonicalFileTab(layout.panelTab))
          ? (canonicalFileTab(layout.panelTab) as ThreadLayout["panelTab"])
          : null;
        const migrateTerminal = layout.terminalOpen === true && rawPanelTab === null;
        const panelTab = migrateTerminal ? ("terminal" as const) : rawPanelTab;
        const panelTabsClosed = migrateTerminal
          ? tabs.closed.filter((id) => id !== "terminal")
          : tabs.closed;
        // Open or closed is one global choice now; an older per-thread value must not override it.
        // The Details card became a popover that opens from the header button; its old open state is dropped.
        const { panelOpen: _global, detailsOpen: _card, ...rest } = layout as ThreadLayout & { panelOpen?: unknown; detailsOpen?: unknown };
        return [key, { ...rest, panelTab, panelTabOrder: tabs.order, panelTabsClosed, terminalOpen: false }];
      }),
  );
}

/**
 * Devices tabs, labels, last device and float are per-person UI state. A saved value may be damaged, name a
 * device the service no longer lists, or carry a window off the screen: only what can be drawn again is kept.
 */
function cleanDevices(value: unknown): DevicesPrefs {
  const raw = isPlainObject(value) ? value : {};
  const ids = (list: unknown): string[] =>
    Array.isArray(list)
      ? [...new Set(list.filter((id): id is string => typeof id === "string" && id.length > 0 && id.length <= 256))].slice(0, 12)
      : [];
  const open = ids(raw.open);
  const active = typeof raw.active === "string" && raw.active.length <= 256 ? raw.active : null;
  if (active !== null && !open.includes(active)) {
    open.unshift(active);
    if (open.length > 12) open.pop();
  }
  const names: Record<string, string> = {};
  if (isPlainObject(raw.names)) {
    for (const [id, name] of Object.entries(raw.names)) {
      const label = typeof name === "string" ? name.trim().slice(0, 60) : "";
      if (label !== "" && id.length > 0 && id.length <= 256 && Object.keys(names).length < 12) names[id] = label;
    }
  }
  const place = isPlainObject(raw.float) ? raw.float : null;
  const number = (value: unknown, fallback: number, min: number, max: number) =>
    typeof value === "number" && Number.isFinite(value) ? Math.min(max, Math.max(min, Math.round(value))) : fallback;
  const floating = place && typeof place.id === "string" && place.id.length > 0 && place.id.length <= 256
    ? {
        id: place.id,
        x: number(place.x, 24, 0, 4000),
        y: number(place.y, 80, 0, 4000),
        width: number(place.width, 360, 280, 720),
      }
    : null;
  if (floating && !open.includes(floating.id)) open.push(floating.id);
  return { open: open.slice(0, 12), active, names, float: floating };
}

const CREW_TRIGGER_KEYS: readonly (keyof CrewNotificationTriggers)[] = [
  "questions",
  "approvals",
  "blockedMerges",
  "failingWatch",
  "dailyDigest",
];

const VALID_BOT_FACE_STYLES: ReadonlySet<BotFaceStyle> = new Set([
  "mochi",
  "baby_boss",
  "peek_a_boo",
  "cap_baby",
  "coffee_hoodie",
  "doodle",
  "pixel",
  "ahoge",
]);

const isBotFaceStyle = (value: unknown): value is BotFaceStyle =>
  typeof value === "string" && VALID_BOT_FACE_STYLES.has(value as BotFaceStyle);

/** Per-trigger Crew notification switches: any missing or non-boolean key falls back to true. */
function cleanCrewNotificationTriggers(value: unknown): CrewNotificationTriggers {
  const raw = isPlainObject(value) ? value : {};
  const cleaned: CrewNotificationTriggers = { ...defaults.crewNotificationTriggers };
  for (const key of CREW_TRIGGER_KEYS) {
    if (typeof raw[key] === "boolean") cleaned[key] = raw[key];
  }
  return cleaned;
}

/** Saved preferences may predate a field or carry a removed value. */
export function savedPrefs(): Partial<Prefs> {
  const stored = readJson<unknown>(PREFS_KEY);
  const raw = isPlainObject(stored) ? (stored as Partial<Prefs>) : {};
  if (raw.recentUrls !== undefined) {
    const clean = recentPages(raw.recentUrls);
    if (JSON.stringify(clean) !== JSON.stringify(raw.recentUrls)) {
      raw.recentUrls = clean;
      writeJson(PREFS_KEY, raw);
    }
  }
  const saved = retainLegacyModelPrefs(migrateShortcutSplitPrefs(migratePrefs(raw)));
  // The favourites list was removed; an old save still carries it.
  delete (saved as Record<string, unknown>).modelFavorites;
  delete (saved as Record<string, unknown>).detailsOpen;
  delete (saved as Record<string, unknown>).leftBarView;
  delete (saved as Record<string, unknown>).autoFloatPreview;
  // The card's collapsed state had a key of its own; the popover has no such state.
  try {
    sessionStorage.removeItem("orbyn.details.collapsed");
  } catch {
    // Not available here; nothing to remove.
  }
  const rawPanelTab = isPanelTab(canonicalFileTab(saved.panelTab))
    ? (canonicalFileTab(saved.panelTab) as Prefs["panelTab"])
    : null;
  const tabs = cleanTabs(canonicalList(saved.panelTabOrder), saved.panelTabsClosed);
  const migrateTerminal = saved.terminalOpen === true && rawPanelTab === null;
  const panelTab = migrateTerminal ? ("terminal" as const) : rawPanelTab;
  const panelTabsClosed = migrateTerminal
    ? tabs.closed.filter((id) => id !== "terminal")
    : tabs.closed;
  const panelOpen = saved.panelOpen === true || migrateTerminal;
  const grouping = saved.projectGrouping;
  const projectGrouping =
    grouping === "repository" || grouping === "repository_path" || grouping === "separate"
      ? grouping
      : defaults.projectGrouping;
  const projectGroupingOverrides = Object.fromEntries(
    Object.entries(saved.projectGroupingOverrides ?? {}).filter(
      ([, mode]) => mode === "repository" || mode === "repository_path" || mode === "separate",
    ),
  );
  const explorerOpen = Object.fromEntries(
    Object.entries(isPlainObject(saved.explorerOpen) ? saved.explorerOpen : {}).filter(([, open]) => typeof open === "boolean"),
  );
  const workspaceLayout = LAYOUT_CHOICES.includes(saved.workspaceLayout as LayoutChoice) ? saved.workspaceLayout : defaults.workspaceLayout;
  return {
    ...saved,
    ...cleanSnapshotPrefs(saved),
    quickLauncherShortcut: cleanChordPref(saved.quickLauncherShortcut, defaults.quickLauncherShortcut),
    panelOpen,
    panelTab,
    panelTabOrder: tabs.order,
    panelTabsClosed,
    terminalOpen: false,
    devices: cleanDevices(saved.devices),
    layouts: cleanLayouts(saved.layouts),
    projectGrouping,
    projectGroupingOverrides,
    workspaceLayout,
    explorerOpen,
    sidebarWidth:
      (saved.sidebarWidth === 224 || saved.sidebarWidth === 260) && !saved.sidebarWidthCustom
        ? DEFAULT_SIDEBAR_WIDTH
        : saved.sidebarWidth ?? defaults.sidebarWidth,
    sidebarWidthCustom: saved.sidebarWidthCustom === true,
    crewNotificationTriggers: cleanCrewNotificationTriggers(saved.crewNotificationTriggers),
    botAnimations: saved.botAnimations !== false,
    botAnimMode:
      saved.botAnimMode === "subtle" || saved.botAnimMode === "expressive" || saved.botAnimMode === "off"
        ? saved.botAnimMode
        : defaults.botAnimMode,
    botFaceStyle: isBotFaceStyle(saved.botFaceStyle) ? saved.botFaceStyle : defaults.botFaceStyle,
    language: typeof saved.language === "string" && saved.language.trim() ? saved.language.trim().slice(0, 16) : defaults.language,
    launchAtLogin: saved.launchAtLogin === true,
    pointAndChatTipDismissed: saved.pointAndChatTipDismissed === true,
    spendCaps: cleanSpendCaps(saved.spendCaps),
    customMcpServers: cleanMcpServers(saved.customMcpServers),
    botCustomizations: cleanBotCustomizations(saved.botCustomizations),
  };
}

const VALID_BOT_PERMS: ReadonlySet<BotPermissionMode> = new Set(["inherit", "supervised", "auto_edits", "auto", "full_access"]);
const cleanSpendCaps = (value: unknown): SpendCapsPrefs => {
  const raw = isPlainObject(value) ? value : {};
  const cap = (v: unknown, fb: number | null) => v === null ? null : typeof v === "number" && Number.isFinite(v) && v > 0 && v <= 100_000 ? Math.round(v * 100) / 100 : fb;
  const pct = typeof raw.alertAtPercent === "number" && Number.isFinite(raw.alertAtPercent) ? Math.min(100, Math.max(10, Math.round(raw.alertAtPercent))) : defaults.spendCaps.alertAtPercent;
  return { dailyCapUsd: cap(raw.dailyCapUsd, defaults.spendCaps.dailyCapUsd), monthlyCapUsd: cap(raw.monthlyCapUsd, defaults.spendCaps.monthlyCapUsd), alertAtPercent: pct, pauseCrewAtLimit: raw.pauseCrewAtLimit === true };
};
const cleanMcpServers = (value: unknown): CustomMcpServerPref[] => !Array.isArray(value) ? [] : value.filter(isPlainObject).slice(0, 64).flatMap((e) => {
  const id = typeof e.id === "string" ? e.id.trim().slice(0, 120) : "", name = typeof e.name === "string" ? e.name.trim().slice(0, 120) : "";
  const transport = e.transport === "http" ? "http" : e.transport === "stdio" ? "stdio" : null;
  if (!id || !name || !transport) return [];
  const env = Array.isArray(e.env) ? e.env.filter(isPlainObject).slice(0, 32).flatMap((x) => typeof x.key === "string" && x.key.trim() ? [{ key: x.key.trim().slice(0, 120), valueRef: typeof x.valueRef === "string" ? x.valueRef.trim().slice(0, 256) : "" }] : []) : [];
  return [{ id, name, transport, ...(typeof e.command === "string" && e.command.trim() ? { command: e.command.trim().slice(0, 1024) } : {}), ...(typeof e.url === "string" && e.url.trim() ? { url: e.url.trim().slice(0, 2048) } : {}), env, enabled: e.enabled !== false }];
});
const cleanBotCustomizations = (value: unknown): Record<string, BotEditorPrefs> => {
  if (!isPlainObject(value)) return {};
  return Object.fromEntries(Object.entries(value).slice(0, 32).flatMap(([id, raw]) => !id.trim() || !isPlainObject(raw) ? [] : [[id, {
    systemInstructions: typeof raw.systemInstructions === "string" ? raw.systemInstructions.slice(0, 4000) : "",
    voiceName: typeof raw.voiceName === "string" && raw.voiceName.trim() ? raw.voiceName.trim().slice(0, 40) : "sage",
    voiceSpeed: typeof raw.voiceSpeed === "number" && Number.isFinite(raw.voiceSpeed) ? Math.min(1.5, Math.max(0.75, Math.round(raw.voiceSpeed * 20) / 20)) : 1.0,
    voiceLanguage: typeof raw.voiceLanguage === "string" && raw.voiceLanguage.trim() ? raw.voiceLanguage.trim().slice(0, 16) : "auto",
    permissionMode: typeof raw.permissionMode === "string" && VALID_BOT_PERMS.has(raw.permissionMode as BotPermissionMode) ? (raw.permissionMode as BotPermissionMode) : "inherit",
    attachedRoutines: Array.isArray(raw.attachedRoutines) ? [...new Set(raw.attachedRoutines.filter((x): x is string => typeof x === "string" && x.trim().length > 0).map((x) => x.trim().slice(0, 120)))].slice(0, 24) : [],
  } satisfies BotEditorPrefs]]));
};

/** Parses a saved keyboard chord pref defensively, falling back to `fallback` when missing or invalid. */
function cleanChordPref(chord: unknown, fallback: Prefs["snapshotShortcut"]): Prefs["snapshotShortcut"] {
  return isPlainObject(chord)
    && chord.kind === "chord" && typeof chord.key === "string" && chord.key !== "" && chord.key.length <= 32
    && (chord.mod === true || chord.shift === true || chord.alt === true || chord.ctrl === true)
    ? { kind: "chord" as const, key: chord.key, mod: chord.mod === true, shift: chord.shift === true, alt: chord.alt === true, ctrl: chord.ctrl === true }
    : fallback;
}

/** Snap Shot settings from a save that may predate them or carry a damaged value (docs/snapshots.md limits). */
function cleanSnapshotPrefs(saved: Partial<Prefs>): Pick<Prefs,
  "snapshotEnabled" | "snapshotShortcut" | "snapshotIncludeAccessibility" | "snapshotPlaySound" |
  "snapshotSound" | "snapshotFlash" | "snapshotAnimations" | "snapshotExcludedApps"> {
  const shortcut = cleanChordPref(saved.snapshotShortcut, defaults.snapshotShortcut);
  const excluded = Array.isArray(saved.snapshotExcludedApps)
    ? [...new Set(saved.snapshotExcludedApps.filter((id): id is string => typeof id === "string").map((id) => id.trim()).filter((id) => id !== "" && id.length <= 255))].slice(0, 64)
    : [];
  return {
    snapshotEnabled: saved.snapshotEnabled !== false,
    // Older macOS recordings stored Option+Space as a nonbreaking space.
    snapshotShortcut: shortcut.key === "\u00a0" ? { ...shortcut, key: " " } : shortcut,
    snapshotIncludeAccessibility: saved.snapshotIncludeAccessibility === true,
    snapshotPlaySound: saved.snapshotPlaySound !== false,
    snapshotSound: saved.snapshotSound === "camera-shutter" ? "camera-shutter" : "soft-pop",
    snapshotFlash: saved.snapshotFlash !== false,
    snapshotAnimations: saved.snapshotAnimations !== false,
    snapshotExcludedApps: excluded,
  };
}
