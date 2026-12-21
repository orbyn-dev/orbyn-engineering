import { THEME_TOKENS } from "../../styles/themes";
import { isMacClient } from "../../lib/platform";
import type { SettingsSection } from "../../product/state/route";

export interface SettingSearchItem {
  id: string;
  title: string;
  section: SettingsSection;
  keywords?: string;
  desktopOnly?: boolean;
  /** The row is drawn only on macOS, where its behaviour exists. */
  macosOnly?: boolean;
  /** The row is drawn only when the client itself is a Mac. */
  macClientOnly?: boolean;
  availability?: "cli" | "accessibility" | "screen_recording";
}

/** Labels shared by the actual rows and search; dynamic records are not settings. */
export const SETTINGS: readonly SettingSearchItem[] = [
  {"id": "projects-actions", "title": "Actions", "section": "projects", "keywords": "commands scripts reusable"},
  {"id": "general-welcome-steps", "title": "Welcome steps", "section": "general"},
  {"id": "general-thread-notifications", "title": "Thread notifications", "section": "general", "keywords": "alerts sound ping"},
  {"id": "general-in-app-notifications", "title": "In-app notifications", "section": "general", "keywords": "toast popup alert"},
  {"id": "general-terminal-agents-waiting", "title": "Terminal agents waiting for you", "section": "general", "keywords": "bell chime alert idle"},
  {"id": "general-terminal-agents-quiet-time", "title": "Quiet time before it counts as waiting", "section": "general", "keywords": "delay timeout wait"},
  {"id": "general-rows", "title": "Details tab rows", "section": "general"},
  {"id": "general-working-section", "title": "Working section", "section": "general"},
  {"id": "general-project-grouping", "title": "Project grouping", "section": "general"},
  {"id": "general-project-order", "title": "Project order", "section": "general"},
  {"id": "general-thread-order", "title": "Thread order", "section": "general"},
  {"id": "general-activity-profile", "title": "Activity profile", "section": "general", "keywords": "battery cpu refresh"},
  {"id": "general-git-fetch-interval-minutes", "title": "Git fetch interval", "section": "general", "keywords": "sync remote refresh poll"},
  {"id": "general-provider-health-interval-minutes", "title": "Provider health interval", "section": "general", "keywords": "status check poll"},
  {"id": "general-prefer-saved-login", "title": "Prefer saved logins", "section": "general", "keywords": "api key credentials environment cli sign in login"},
  {"id": "general-snap-shot", "title": "Snap Shot", "section": "general", "keywords": "screenshot capture screen window plugins"},
  {"id": "general-crew-turn-budget", "title": "Crew turn budget", "section": "general", "keywords": "limit max turns"},
  {"id": "crew-default-new-thread-mode", "title": "Default mode for new threads", "section": "crew", "keywords": "chief of staff team solo default new thread mode"},
  {"id": "crew-auto-setup-new-projects", "title": "Auto-setup new projects", "section": "crew", "keywords": "chief of staff scan detect propose"},
  {"id": "crew-bot-face-animations", "title": "Bot face animations", "section": "crew", "keywords": "agent agents bots motion subtle expressive reduced"},
  {"id": "crew-default-bot-face-style", "title": "Default bot face style", "section": "crew", "keywords": "avatar face style mochi baby boss peek a boo cap hoodie doodle pixel ahoge"},
  {"id": "crew-default-team-template", "title": "Default team template", "section": "crew", "keywords": "roles agents bots chief of staff builder reviewer researcher provider model"},
  {"id": "crew-per-project-teams", "title": "Per-project teams", "section": "crew", "keywords": "overrides repository setup custom"},
  {"id": "crew-max-parallel-bots", "title": "Max parallel bots", "section": "crew", "keywords": "agents concurrency workers limit advanced"},
  {"id": "crew-turn-limit-per-task", "title": "Turn limit per task", "section": "crew", "keywords": "turns budget pause limit advanced"},
  {"id": "crew-clean-up-bot-worktrees", "title": "Clean up bot worktrees", "section": "crew", "keywords": "worktree cleanup archive complete advanced"},
  {"id": "crew-execution-policy", "title": "Execution policy", "section": "crew", "keywords": "crew chief finite continuous wake limit ceiling"},
  {"id": "crew-chief-wake-ceiling", "title": "Chief wake ceiling", "section": "crew", "keywords": "crew execution policy wake ceiling limit"},
  {"id": "crew-device-notifications", "title": "Device notifications", "section": "crew", "keywords": "alerts questions approvals digest notifications"},
  {"id": "general-keep-the-computer-awake-during-runs", "title": "Keep the computer awake during runs", "section": "general", "keywords": "sleep power caffeine"},
  {"id": "general-check-providers-for-updates", "title": "Check providers for updates", "section": "general", "keywords": "upgrade version cli"},
  {"id": "threads-continue-after-update", "title": "Continue threads after an update", "section": "threads"},
  {"id": "general-base-directory", "title": "Base directory", "section": "general", "keywords": "folder projects path"},
  {"id": "general-unpin-confirmation", "title": "Unpin confirmation", "section": "general"},
  {"id": "general-archive-confirmation", "title": "Archive confirmation", "section": "general"},
  {"id": "general-delete-confirmation", "title": "Delete confirmation", "section": "general"},
  {"id": "general-quit-confirmation", "title": "Quit confirmation", "section": "general", "macosOnly": true, "keywords": "close exit shortcut"},
  {"id": "general-quick-launcher", "title": "Quick launcher", "section": "general", "desktopOnly": true, "keywords": "hotkey shortcut command palette"},
  {"id": "threads-import-history", "title": "Import history", "section": "threads"},
  {"id": "about-triage", "title": "Triage a problem", "section": "about"},
  {"id": "chat-chat-width", "title": "Chat width", "section": "chat", "keywords": "column reading width narrow wide"},
  {"id": "chat-timestamp-format", "title": "Timestamp format", "section": "chat", "keywords": "time clock 12 24"},
  {"id": "chat-word-wrap", "title": "Word wrap", "section": "chat", "keywords": "line wrap scroll"},
  {"id": "chat-math-rendering", "title": "Render maths", "section": "chat", "keywords": "latex katex equations"},
  {"id": "chat-open-changes-after-large-turns", "title": "Open Changes after large turns", "section": "chat", "keywords": "diff panel auto"},
  {"id": "chat-search-engine", "title": "Search engine", "section": "chat"},
  {"id": "threads-agent-browser-access", "title": "Let agents use the browser", "section": "threads"},
  {"id": "chat-open-links-in", "title": "Open links in", "section": "chat", "keywords": "external browser tab"},
  {"id": "chat-open-links-from-other-apps", "title": "Open links from other apps here", "section": "chat", "macClientOnly": true, "keywords": "default browser macos"},
  {"id": "chat-float-pages-agents-open", "title": "Float pages agents open", "section": "chat", "keywords": "preview popup overlay"},
  {"id": "chat-keep-checkout-and-branch-visible", "title": "Keep checkout and branch visible", "section": "chat", "keywords": "folder path composer"},
  {"id": "chat-show-skills-in-the-slash-menu", "title": "Show skills in the slash menu", "section": "chat", "keywords": "commands autocomplete"},
  {"id": "chat-send-shortcut", "title": "Send shortcut", "section": "chat", "keywords": "enter key submit"},
  {"id": "chat-while-a-turn-runs-enter", "title": "While a turn runs, Enter", "section": "chat", "keywords": "queue steer interrupt"},
  {"id": "chat-default-access-mode", "title": "Default access mode", "section": "chat", "keywords": "permissions approval trust"},
  {"id": "chat-show-answers", "title": "Show answers", "section": "chat", "keywords": "streaming response output"},
  {"id": "chat-warm-next-turn", "title": "Warm the next turn", "section": "chat", "keywords": "prewarm process claude start early"},
  {"id": "chat-snooze-until-limits-reset", "title": "Snooze until limits reset", "section": "chat", "keywords": "rate limit pause wait"},
  {"id": "chat-resume-after-usage-limits", "title": "Resume after usage limits", "section": "chat", "keywords": "rate limit continue auto"},
  {"id": "diffs-diff-view", "title": "Diff view", "section": "diffs"},
  {"id": "diffs-ignore-whitespace-changes", "title": "Ignore whitespace changes", "section": "diffs"},
  {"id": "diffs-open-pull-request-links-here", "title": "Open pull request links here", "section": "diffs"},
  {"id": "diffs-merge-method", "title": "Merge method", "section": "diffs", "keywords": "pull request"},
  {"id": "diffs-remove-agent-credits-on-merge", "title": "Remove agent credits on merge", "section": "diffs", "keywords": "pull request"},
  {"id": "diffs-review-guides", "title": "Review guides", "section": "diffs", "keywords": "pull request"},
  {"id": "diffs-guide-instructions", "title": "Guide instructions", "section": "diffs", "keywords": "pull request"},
  {"id": "diffs-guide-model", "title": "Guide model", "section": "diffs", "keywords": "pull request"},
  {"id": "general-poll-pull-requests", "title": "Poll pull requests in the background", "section": "general", "keywords": "pull request linked poll network refresh"},
  {"id": "general-new-threads-start-in", "title": "New threads start in", "section": "general", "keywords": "folder directory workspace copy"},
  {"id": "browser-profiles", "title": "Browser profiles", "section": "browser", "keywords": "cookies login session sign in"},
  {"id": "worktrees-start-from-origin", "title": "Start from origin", "section": "worktrees"},
  {"id": "worktrees-submodules", "title": "Submodules", "section": "worktrees"},
  {"id": "worktrees-naming", "title": "Branch naming", "section": "worktrees"},
  {"id": "worktrees-branch-prefix", "title": "Branch prefix", "section": "worktrees"},
  {"id": "worktrees-branch-name-instructions", "title": "Branch name instructions", "section": "worktrees"},
  {"id": "source-control-coauthor-attribution", "title": "Co-authored attribution", "section": "source-control", "keywords": "co-author co-authored-by attribution trailer credits commit pull request issue"},
  {"id": "source-control-automatic-pull", "title": "Automatically pull", "section": "source-control"},
  {"id": "source-control-repository-access", "title": "Repository access", "section": "source-control", "keywords": "check host Azure DevOps Forgejo automatic detection"},
  {"id": "source-control-writing-style", "title": "Writing style", "section": "source-control"},
  {"id": "labs-context-window-indicator", "title": "Context window indicator", "section": "labs"},
  {"id": "tasks-skip-near-limit", "title": "Skip a run when a limit is near", "section": "tasks"},
  {"id": "tasks-notify-runs", "title": "Notify when a run finishes or fails", "section": "tasks"},
  {"id": "appearance-interface-size", "title": "Interface size", "section": "appearance", "keywords": "zoom text scale"},
  {"id": "appearance-chat-size", "title": "Chat size", "section": "appearance", "keywords": "font text message size"},
  {"id": "appearance-code-size", "title": "Code size", "section": "appearance", "keywords": "font text diff size"},
  {"id": "appearance-terminal-size", "title": "Terminal size", "section": "appearance", "keywords": "font text console size"},
  {"id": "appearance-interface-font", "title": "Interface font", "section": "appearance", "keywords": "typeface family ui"},
  {"id": "appearance-code-font", "title": "Code font", "section": "appearance", "keywords": "typeface monospace family"},
  {"id": "appearance-theme", "title": "Theme", "section": "appearance", "keywords": "dark light dim mode colour color"},
  {"id": "appearance-layout", "title": "Show sidebar", "section": "appearance", "keywords": "layout sidebar panels columns reading console ledger focus"},
  {"id": "appearance-wrap-titles", "title": "Wrap long chat titles", "section": "appearance", "keywords": "sidebar density compact multiline"},
  {"id": "appearance-contrast", "title": "Contrast", "section": "appearance", "keywords": "high borders readability"},
  {"id": "appearance-font-smoothing", "title": "Font smoothing", "section": "appearance", "macClientOnly": true, "keywords": "antialiasing crisp text"},
  {"id": "appearance-environment-identification", "title": "Environment identification", "section": "appearance"},
  {"id": "appearance-default-theme", "title": "Default theme", "section": "appearance"},
  {"id": "appearance-environment-icon", "title": "Environment icon", "section": "appearance"},
  {"id": "appearance-effort-display", "title": "Effort display", "section": "appearance", "keywords": "thinking reasoning composer"},
  {"id": "threads-group-by-project", "title": "Group threads by project", "section": "threads"},
  {"id": "threads-add-a-preset", "title": "Add a preset", "section": "threads"},
  {"id": "threads-settle-idle-threads", "title": "Settle idle threads", "section": "threads"},
  {"id": "threads-settle-on-merge", "title": "Settle on merge", "section": "threads"},
  {"id": "threads-keep-pull-requests", "title": "Keep threads with open pull requests", "section": "threads"},
  {"id": "threads-title-instructions", "title": "Title instructions", "section": "threads"},
  {"id": "threads-name-new-threads", "title": "Name new threads automatically", "section": "threads"},
  {"id": "threads-recover-context", "title": "Recover context automatically", "section": "threads", "keywords": "host trigger compaction context recovery memory summarize"},
  {"id": "threads-handoff-token-budget", "title": "Handoff token budget", "section": "threads", "keywords": "context handoff token budget cap 1k 64k 16k"},
  {"id": "threads-handoff-auto-rotate", "title": "Auto-rotate session when context is full", "section": "threads", "keywords": "context handoff auto rotate session full overflow"},
  {"id": "threads-text-generators", "title": "Text generators", "section": "threads"},
  {"id": "secrets-terminal-blocks", "title": "Terminal blocks", "section": "secrets"},
  {"id": "secrets-what-agents-read", "title": "What agents read", "section": "secrets"},
  {"id": "secrets-crew-ledger", "title": "Crew ledger and Crew objects", "section": "secrets"},
  {"id": "secrets-projects-off", "title": "Projects with redaction off", "section": "secrets"},
  {"id": "maintenance-traces", "title": "Traces", "section": "maintenance"},
  {"id": "maintenance-metrics", "title": "Metrics", "section": "maintenance"},
  {"id": "maintenance-logs", "title": "Logs", "section": "maintenance"},
  {"id": "worktrees-automatic-cleanup", "title": "Automatic worktree cleanup", "section": "worktrees"},
  {"id": "worktrees-delete-settled", "title": "Delete settled worktrees", "section": "worktrees"},
  {"id": "maintenance-crew-free-disk-space", "title": "Free disk space Crew needs", "section": "maintenance", "keywords": "storage minimum GB worktrees"},
  {"id": "maintenance-browser-artifacts-days", "title": "Delete old browser artifacts", "section": "maintenance"},
  {"id": "maintenance-logs-days", "title": "Delete old rotated logs", "section": "maintenance"},
  {"id": "maintenance-run-the-rules", "title": "Delete now", "section": "maintenance"},
  {"id": "maintenance-database", "title": "Database", "section": "maintenance"},
  {"id": "maintenance-check-for-updates", "title": "Check for updates", "section": "maintenance"},
  { id: "maintenance-sem-status", title: "Semantic VCS (sem)", section: "maintenance", keywords: "sem semantic diff impact certify local offline" },
  {"id": "maintenance-background-checks", "title": "Background checks", "section": "maintenance"},
  { id: "maintenance-reset-app-data", title: "Reset app data", section: "maintenance", keywords: "reset wipe erase factory fresh start clear all data danger" },
  {"id": "about-check-for-updates-automatically", "title": "Check for updates automatically", "section": "about"},
  {"id": "about-app-update-mode", "title": "Install app updates", "section": "about", "keywords": "automatic notify off update app restart"},
  {"id": "projects-default-model", "title": "Default model", "section": "projects", "keywords": "provider model automatic inheritance"},
  {"id": "projects-effort-and-options", "title": "Effort and options", "section": "projects", "keywords": "effort reasoning options service tier speed"},
  {"id": "projects-fallback-model", "title": "Fallback model", "section": "projects", "keywords": "backup model unavailable"},
  {"id": "browser-preview-zoom", "title": "Preview zoom", "section": "browser", "keywords": "browser page zoom scale"},
  {"id": "browser-preview-appearance", "title": "Preview appearance", "section": "browser", "keywords": "browser page appearance light dark system theme"},
  {"id": "general-command-line-tool", "title": "Command line tool", "section": "general", "desktopOnly": true, "availability": "cli"},
  {"id": "appearance-dark-theme", "title": "Dark theme", "section": "appearance", "keywords": "preset palette scheme"},
  {"id": "appearance-light-theme", "title": "Light theme", "section": "appearance", "keywords": "preset palette scheme"},
  {"id": "general-accessibility", "title": "Accessibility", "section": "general", "desktopOnly": true, "availability": "accessibility"},
  {"id": "general-screen-recording", "title": "Screen Recording", "section": "general", "desktopOnly": true, "availability": "screen_recording"},
  { id: "appearance-panel-animations", title: "Panel animations", section: "appearance", keywords: "motion reduce slide speed" },
  { id: "connections-view", title: "Connection states", section: "connections" },
  { id: "connections-device-network", title: "Device network", section: "connections" },
  { id: "connections-orbyn-service", title: "Orbyn service", section: "connections" },
  { id: "connections-engine-hosts", title: "Engine hosts", section: "connections" },
  { id: "connections-installed-providers", title: "Installed providers", section: "connections", keywords: "agents claude codex gemini cli deepseek dsh" },
  { id: "tools-streaming-voice", title: "Streaming Voice", section: "tools", keywords: "voice microphone speech dictation streaming input" },
  { id: "tools-computer-use", title: "Computer Use", section: "tools", keywords: "computer use desktop control screen automation input" },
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
  // A short initialism must not also match every occurrence of “project” and “provider”.
  return SETTINGS.filter((item) => (!item.desktopOnly || desktop) && (!item.macosOnly || macos) && (!item.macClientOnly || isMacClient()) && (!item.availability || !available || available.has(item.availability)) && words.every((word) =>
    word === "pr" || word === "prs" ? item.title.toLocaleLowerCase().includes("pull request") || item.keywords?.includes("pull request") :
    `${item.title} ${item.keywords ?? ""} ${item.section}`.normalize("NFKC").toLocaleLowerCase().includes(word)));
}
