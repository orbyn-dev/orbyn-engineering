import type { ProjectSettingsSelection } from "../../../generated/ProjectSettingsSelection";

export const SETTINGS_SECTIONS = ["general", "crew", "providers", "safety", "secrets", "maintenance"] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];
export type LegacySettingsSection = "appearance" | "chat" | "harness" | "budgets" | "keybindings" | "projects" | "source-control" | "account";
export type AnySettingsSection = SettingsSection | LegacySettingsSection;
export const SOURCE_CONTROL_TABS = ["git-prs", "worktrees", "forges"] as const;
export type SourceControlTab = (typeof SOURCE_CONTROL_TABS)[number];
export const ROW_KEY = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;

const LEGACY_PARENT = new Map<string, SettingsSection>([
  ["appearance", "general"], ["chat", "general"], ["harness", "providers"], ["source-control", "providers"],
  ["keybindings", "maintenance"], ["projects", "maintenance"], ["account", "maintenance"],
]);

/** Maps any canonical or legacy section slug onto its consolidated top-level section. */
export function canonicalSettingsSection(section: AnySettingsSection | null | undefined): SettingsSection {
  if (!section) return "general";
  return LEGACY_PARENT.get(section) ?? (section as SettingsSection);
}

const RETIRED_GIT_ROWS = new Map<string, string>([
  ["remove-agent-credits-on-merge", "coauthor-attribution"], ["naming", "branch-naming"], ["automatic-cleanup", "automatic-worktree-cleanup"],
  ["delete-settled", "delete-settled-worktrees"], ["guide-instructions", "review-guides"], ["guide-model", "review-guides"],
]);
const RETIRED_ABOUT_ROWS = new Map([["triage", "triage"], ["app-update-mode", "app-update-mode"]]);
const DROPPED_THREAD_ROWS = new Set(["group-by-project", "add-a-preset", "text-generators", "continue-after-update"]);
const RETIRED_THREAD_ROWS = new Map([["title-instructions", "name-new-threads"]]);
const SAFETY_CHAT_ROWS = new Set(["default-access-mode", "new-threads-start-in"]);
const PROVIDER_PROJECT_ROWS = new Set(["default-model", "effort-and-options", "fallback-model"]);
const SIMPLE_ALIASES = new Map<string, SettingsSection>([
  ["harness", "providers"],
  ["keybindings", "maintenance"], ["shortcuts", "maintenance"], ["account", "maintenance"], ["system", "maintenance"],
  ["privacy", "secrets"], ["vault", "secrets"], ["permissions", "safety"], ["permissions-safety", "safety"],
]);

export const LEGACY_SETTINGS_HASH_RE = /^#\/settings\/(?:about|connections|diffs|worktrees|threads|appearance|chat|harness|keybindings|shortcuts|projects|git|source-control|privacy|vault|account|system|crew-bots|permissions|permissions-safety|general\/(?:poll-pull-requests|quick-launcher)|labs\/(?:multiline-rows|context-window-indicator))(?:\/|\?|$)/;

export type LegacySettingsResolution =
  | { name: "archive" }
  | { name: "usage" }
  | { name: "plugins"; plugin: string }
  | { name: "tasks"; task?: string; edit?: boolean }
  | { name: "settings"; section: SettingsSection; tab?: SourceControlTab; row?: string; selection?: ProjectSettingsSelection; machine?: string };

/** Resolves legacy `#/settings/<alias>` addresses to their consolidated parent section. */
export function resolveLegacySettingsRoute(first: string | undefined, second: string | undefined, params: URLSearchParams, selection: ProjectSettingsSelection | undefined, machineProp: { machine?: string }): LegacySettingsResolution | null {
  const scope = { ...(selection ? { selection } : {}), ...machineProp };
  const row = second && ROW_KEY.test(second) ? second : undefined;
  const tab = SOURCE_CONTROL_TABS.find((entry) => entry === params.get("tab"));
  if (!first) return null;
  if (first === "archive") return { name: "archive" };
  if (first === "budgets" || first === "usage" || first === "usage-budgets") return { name: "usage" };
  if (first === "connections") return { name: "settings", section: "maintenance" };
  if (first === "about") { const mapped = row ? RETIRED_ABOUT_ROWS.get(row) : undefined; return { name: "settings", section: "maintenance", ...(mapped ? { row: mapped } : {}) }; }
  if (first === "appearance") {
    if (second === "default-theme" || second === "environment-icon") return { name: "settings", section: "maintenance", row: second };
    const mapped = second === "theme-editor" ? undefined : row;
    return { name: "settings", section: "general", ...(mapped ? { row: mapped } : {}), ...scope };
  }
  if (first === "tools") return { name: "plugins", plugin: second === "streaming-voice" ? "streaming_voice" : second === "computer-use" ? "computer_use" : "mcp" };
  if (first === "browser") return { name: "plugins", plugin: "browser" };
  if (first === "tasks") return { name: "tasks", ...(params.has("task") ? { task: params.get("task") ?? "", ...(params.get("edit") === "1" ? { edit: true } : {}) } : {}) };
  if (first === "labs") return second === "multiline-rows" ? { name: "settings", section: "general", row: "wrap-titles" } : second === "context-window-indicator" ? { name: "settings", section: "general", row: "context-window-indicator" } : { name: "plugins", plugin: "labs" };
  if (first === "diffs" || first === "worktrees") {
    const mapped = row ? (RETIRED_GIT_ROWS.get(row) ?? row) : undefined;
    const dropped = first === "diffs" && (second === "diff-view" || second === "ignore-whitespace-changes");
    const targetTab: SourceControlTab = first === "worktrees" ? "worktrees" : "git-prs";
    return { name: "settings", section: "providers", tab: targetTab, ...(mapped && !dropped ? { row: mapped } : {}), ...scope };
  }
  if (first === "source-control" || first === "git") return { name: "settings", section: "providers", tab: tab ?? "git-prs", ...(row ? { row } : {}), ...scope };
  if (first === "general" && second === "poll-pull-requests") return { name: "settings", section: "providers", row: "poll-pull-requests", ...scope };
  if (first === "general" && second === "quick-launcher") return { name: "settings", section: "maintenance", row: "quick-launcher", ...scope };
  if (first === "threads") { const mapped = row && !DROPPED_THREAD_ROWS.has(row) ? (RETIRED_THREAD_ROWS.get(row) ?? row) : undefined; return { name: "settings", section: "general", ...(mapped ? { row: mapped } : {}), ...scope }; }
  if (first === "chat") {
    if (second === "warm-next-turn") return { name: "settings", section: "providers", ...scope };
    if (second === "while-a-turn-runs-enter") return { name: "settings", section: "general", row: "enter-while-running", ...scope };
    if (row && SAFETY_CHAT_ROWS.has(row)) return { name: "settings", section: "safety", row, ...scope };
    return { name: "settings", section: "general", ...(row ? { row } : {}), ...scope };
  }
  if (first === "projects") return row && PROVIDER_PROJECT_ROWS.has(row) ? { name: "settings", section: "providers", row, ...scope } : { name: "settings", section: "maintenance", ...(row ? { row } : {}), ...scope };
  if (first === "crew-bots") return { name: "settings", section: "crew", ...scope };
  const simple = SIMPLE_ALIASES.get(first);
  return simple ? { name: "settings", section: simple, ...(row ? { row } : {}), ...scope } : null;
}
