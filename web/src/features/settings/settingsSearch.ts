import { THEME_TOKENS } from "../../styles/themes";
import { isMacClient } from "../../lib/platform";
import type { SettingsSection } from "../../product/state/route";

export interface SettingSearchItem {
  id: string;
  title: string;
  section: SettingsSection;
  desktopOnly?: boolean;
  /** The row is drawn only on macOS, where its behaviour exists. */
  macosOnly?: boolean;
  /** The row is drawn only when the client itself is a Mac. */
  macClientOnly?: boolean;
  availability?: "cli" | "accessibility" | "screen_recording";
}

/** Labels shared by the actual rows and search; dynamic records are not settings. */
export const SETTINGS: readonly SettingSearchItem[] = [
  {"id": "projects-actions", "title": "Actions", "section": "projects"},
  {"id": "general-welcome-steps", "title": "Welcome steps", "section": "general"},
  {"id": "general-thread-notifications", "title": "Thread notifications", "section": "general"},
  {"id": "general-in-app-notifications", "title": "In-app notifications", "section": "general"},
  {"id": "general-terminal-agents-waiting", "title": "Terminal agents waiting for you", "section": "general"},
  {"id": "general-terminal-agents-quiet-time", "title": "Quiet time before it counts as waiting", "section": "general"},
  {"id": "general-rows", "title": "Rows", "section": "general"},
  {"id": "general-working-section", "title": "Working section", "section": "general"},
  {"id": "general-project-grouping", "title": "Project grouping", "section": "general"},
  {"id": "general-project-order", "title": "Project order", "section": "general"},
  {"id": "general-thread-order", "title": "Thread order", "section": "general"},
  {"id": "general-activity-profile", "title": "Activity profile", "section": "general"},
  {"id": "general-git-fetch-interval-minutes", "title": "Git fetch interval", "section": "general"},
  {"id": "general-provider-health-interval-minutes", "title": "Provider health interval", "section": "general"},
  {"id": "general-crew-turn-budget", "title": "Crew turn budget", "section": "general"},
  {"id": "crew-free-disk-space", "title": "Free disk space Crew needs", "section": "crew"},
  {"id": "general-keep-the-computer-awake-during-runs", "title": "Keep the computer awake during runs", "section": "general"},
  {"id": "general-check-providers-for-updates", "title": "Check providers for updates", "section": "general"},
  {"id": "threads-continue-after-update", "title": "Continue threads after an update", "section": "threads"},
  {"id": "general-base-directory", "title": "Base directory", "section": "general"},
  {"id": "general-unpin-confirmation", "title": "Unpin confirmation", "section": "general"},
  {"id": "general-archive-confirmation", "title": "Archive confirmation", "section": "general"},
  {"id": "general-delete-confirmation", "title": "Delete confirmation", "section": "general"},
  {"id": "general-quit-confirmation", "title": "Quit confirmation", "section": "general", "macosOnly": true},
  {"id": "general-quick-launcher", "title": "Quick launcher", "section": "general", "desktopOnly": true},
  {"id": "threads-import-history", "title": "Import history", "section": "threads"},
  {"id": "about-triage", "title": "Triage a problem", "section": "about"},
  {"id": "chat-chat-width", "title": "Chat width", "section": "chat"},
  {"id": "chat-timestamp-format", "title": "Timestamp format", "section": "chat"},
  {"id": "chat-word-wrap", "title": "Word wrap", "section": "chat"},
  {"id": "chat-math-rendering", "title": "Render maths", "section": "chat"},
  {"id": "chat-open-changes-after-large-turns", "title": "Open Changes after large turns", "section": "chat"},
  {"id": "chat-search-engine", "title": "Search engine", "section": "chat"},
  {"id": "threads-agent-browser-access", "title": "Let agents use the browser", "section": "threads"},
  {"id": "chat-open-links-in", "title": "Open links in", "section": "chat"},
  {"id": "chat-open-links-from-other-apps", "title": "Open links from other apps here", "section": "chat", "macClientOnly": true},
  {"id": "chat-float-pages-agents-open", "title": "Float pages agents open", "section": "chat"},
  {"id": "chat-keep-checkout-and-branch-visible", "title": "Keep checkout and branch visible", "section": "chat"},
  {"id": "chat-show-skills-in-the-slash-menu", "title": "Show skills in the slash menu", "section": "chat"},
  {"id": "chat-send-shortcut", "title": "Send shortcut", "section": "chat"},
  {"id": "chat-while-a-turn-runs-enter", "title": "While a turn runs, Enter", "section": "chat"},
  {"id": "chat-default-access-mode", "title": "Default access mode", "section": "chat"},
  {"id": "chat-show-answers", "title": "Show answers", "section": "chat"},
  {"id": "chat-compact-idle-threads", "title": "Compact idle threads", "section": "chat"},
  {"id": "chat-idle-compaction", "title": "Idle compaction", "section": "chat"},
  {"id": "chat-snooze-until-limits-reset", "title": "Snooze until limits reset", "section": "chat"},
  {"id": "chat-resume-after-usage-limits", "title": "Resume after usage limits", "section": "chat"},
  {"id": "diffs-diff-view", "title": "Diff view", "section": "diffs"},
  {"id": "diffs-ignore-whitespace-changes", "title": "Ignore whitespace changes", "section": "diffs"},
  {"id": "diffs-open-pull-request-links-here", "title": "Open pull request links here", "section": "diffs"},
  {"id": "diffs-merge-method", "title": "Merge method", "section": "diffs"},
  {"id": "diffs-remove-agent-credits-on-merge", "title": "Remove agent credits on merge", "section": "diffs"},
  {"id": "diffs-review-guides", "title": "Review guides", "section": "diffs"},
  {"id": "diffs-guide-instructions", "title": "Guide instructions", "section": "diffs"},
  {"id": "diffs-guide-model", "title": "Guide model", "section": "diffs"},
  {"id": "general-new-threads-start-in", "title": "New threads start in", "section": "general"},
  {"id": "browser-profiles", "title": "Browser profiles", "section": "browser"},
  {"id": "worktrees-start-from-origin", "title": "Start from origin", "section": "worktrees"},
  {"id": "worktrees-submodules", "title": "Submodules", "section": "worktrees"},
  {"id": "worktrees-naming", "title": "Branch naming", "section": "worktrees"},
  {"id": "worktrees-branch-prefix", "title": "Branch prefix", "section": "worktrees"},
  {"id": "worktrees-branch-name-instructions", "title": "Branch name instructions", "section": "worktrees"},
  {"id": "source-control-automatic-pull", "title": "Automatically pull", "section": "source-control"},
  {"id": "source-control-writing-style", "title": "Writing style", "section": "source-control"},
  {"id": "labs-multiline-rows", "title": "Multiline rows", "section": "labs"},
  {"id": "labs-context-window-indicator", "title": "Context window indicator", "section": "labs"},
  {"id": "tasks-skip-near-limit", "title": "Skip a run when a limit is near", "section": "tasks"},
  {"id": "tasks-notify-runs", "title": "Notify when a run finishes or fails", "section": "tasks"},
  {"id": "appearance-interface-size", "title": "Interface size", "section": "appearance"},
  {"id": "appearance-chat-size", "title": "Chat size", "section": "appearance"},
  {"id": "appearance-code-size", "title": "Code size", "section": "appearance"},
  {"id": "appearance-terminal-size", "title": "Terminal size", "section": "appearance"},
  {"id": "appearance-interface-font", "title": "Interface font", "section": "appearance"},
  {"id": "appearance-code-font", "title": "Code font", "section": "appearance"},
  {"id": "appearance-theme", "title": "Theme", "section": "appearance"},
  {"id": "appearance-layout", "title": "Layout", "section": "appearance"},
  {"id": "appearance-contrast", "title": "Contrast", "section": "appearance"},
  {"id": "appearance-font-smoothing", "title": "Font smoothing", "section": "appearance", "macClientOnly": true},
  {"id": "appearance-environment-identification", "title": "Environment identification", "section": "appearance"},
  {"id": "appearance-default-theme", "title": "Default theme", "section": "appearance"},
  {"id": "appearance-environment-icon", "title": "Environment icon", "section": "appearance"},
  {"id": "appearance-effort-display", "title": "Effort display", "section": "appearance"},
  {"id": "threads-group-by-project", "title": "Group threads by project", "section": "threads"},
  {"id": "threads-add-a-preset", "title": "Add a preset", "section": "threads"},
  {"id": "threads-settle-idle-threads", "title": "Settle idle threads", "section": "threads"},
  {"id": "threads-settle-on-merge", "title": "Settle on merge", "section": "threads"},
  {"id": "threads-keep-pull-requests", "title": "Keep threads with open pull requests", "section": "threads"},
  {"id": "threads-title-instructions", "title": "Title instructions", "section": "threads"},
  {"id": "threads-name-new-threads", "title": "Name new threads automatically", "section": "threads"},
  {"id": "threads-text-generators", "title": "Text generators", "section": "threads"},
  {"id": "threads-title-model", "title": "Title model", "section": "threads"},
  {"id": "secrets-terminal-blocks", "title": "Terminal blocks", "section": "secrets"},
  {"id": "secrets-what-agents-read", "title": "What agents read", "section": "secrets"},
  {"id": "secrets-crew-ledger", "title": "Crew ledger and Crew objects", "section": "secrets"},
  {"id": "secrets-projects-off", "title": "Projects with redaction off", "section": "secrets"},
  {"id": "maintenance-traces", "title": "Traces", "section": "maintenance"},
  {"id": "maintenance-metrics", "title": "Metrics", "section": "maintenance"},
  {"id": "maintenance-logs", "title": "Logs", "section": "maintenance"},
  {"id": "worktrees-automatic-cleanup", "title": "Automatic worktree cleanup", "section": "worktrees"},
  {"id": "worktrees-delete-settled", "title": "Delete settled worktrees", "section": "worktrees"},
  {"id": "maintenance-browser-artifacts-days", "title": "Delete old browser artifacts", "section": "maintenance"},
  {"id": "maintenance-logs-days", "title": "Delete old rotated logs", "section": "maintenance"},
  {"id": "maintenance-run-the-rules", "title": "Delete now", "section": "maintenance"},
  {"id": "maintenance-database", "title": "Database", "section": "maintenance"},
  {"id": "maintenance-check-for-updates", "title": "Check for updates", "section": "maintenance"},
  {"id": "maintenance-background-checks", "title": "Background checks", "section": "maintenance"},
  {"id": "about-check-for-updates-automatically", "title": "Check for updates automatically", "section": "about"},
  {"id": "general-command-line-tool", "title": "Command line tool", "section": "general", "desktopOnly": true, "availability": "cli"},
  {"id": "appearance-dark-theme", "title": "Dark theme", "section": "appearance"},
  {"id": "appearance-light-theme", "title": "Light theme", "section": "appearance"},
  {"id": "general-accessibility", "title": "Accessibility", "section": "general", "desktopOnly": true, "availability": "accessibility"},
  {"id": "general-screen-recording", "title": "Screen Recording", "section": "general", "desktopOnly": true, "availability": "screen_recording"},
  { id: "appearance-panel-animations", title: "Panel animations", section: "appearance" },
  { id: "connections-view", title: "Connection states", section: "connections" },
  { id: "connections-device-network", title: "Device network", section: "connections" },
  { id: "connections-orbyn-service", title: "Orbyn service", section: "connections" },
  { id: "connections-engine-hosts", title: "Engine hosts", section: "connections" },
  { id: "connections-installed-providers", title: "Installed providers", section: "connections" },
  ...THEME_TOKENS.map(([token, title]) => ({ id: `appearance-color-${token.replace(/^--/, "")}`, title, section: "appearance" as const })),
];

export function settingsLabel(id: string): string {
  const item = SETTINGS.find((entry) => entry.id === id);
  if (!item) throw new Error(`Unknown setting: ${id}`);
  return item.title;
}

export function settingSearchId(section: SettingsSection, title: string): string | undefined {
  return SETTINGS.find((item) => item.section === section && item.title === title)?.id;
}

/** `macos` is the platform the service reports, from `api.info()`: a macOS-only row is left out everywhere else. */
export function searchSettings(query: string, desktop: boolean, available?: ReadonlySet<SettingSearchItem["availability"]>, macos = false): readonly SettingSearchItem[] {
  const words = query.normalize("NFKC").toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  return SETTINGS.filter((item) => (!item.desktopOnly || desktop) && (!item.macosOnly || macos) && (!item.macClientOnly || isMacClient()) && (!item.availability || !available || available.has(item.availability)) && words.every((word) =>
    `${item.title} ${item.section}`.normalize("NFKC").toLocaleLowerCase().includes(word)));
}
