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
  {"id": "crew-review-capacity", "title": "Review capacity", "section": "crew", "keywords": "review queue limit pause low priority advanced"},
  {"id": "crew-use-lessons", "title": "Use lessons", "section": "crew", "keywords": "lessons learned brief memory repository advanced"},
  {"id": "crew-device-notifications", "title": "Device notifications", "section": "crew", "keywords": "alerts questions approvals digest notifications"},
  {"id": "general-keep-the-computer-awake-during-runs", "title": "Keep the computer awake during runs", "section": "general", "keywords": "sleep power caffeine"},
  {"id": "general-check-providers-for-updates", "title": "Check providers for updates", "section": "general", "keywords": "upgrade version cli"},
  {"id": "maintenance-continue-after-update", "title": "Continue threads after an update", "section": "maintenance", "keywords": "resume threads restart update"},
  {"id": "general-base-directory", "title": "Base directory", "section": "general", "keywords": "folder projects path"},
  {"id": "general-unpin-confirmation", "title": "Unpin confirmation", "section": "general"},
  {"id": "general-archive-confirmation", "title": "Archive confirmation", "section": "general"},
  {"id": "general-delete-confirmation", "title": "Delete confirmation", "section": "general"},
  {"id": "general-quit-confirmation", "title": "Quit confirmation", "section": "general", "macosOnly": true, "keywords": "close exit shortcut"},
  {"id": "general-quick-launcher", "title": "Quick launcher", "section": "general", "desktopOnly": true, "keywords": "hotkey shortcut command palette"},
  {"id": "threads-import-history", "title": "Import history", "section": "threads"},
  {"id": "maintenance-triage", "title": "Triage a problem", "section": "maintenance", "keywords": "support bug report about"},
  {"id": "chat-chat-width", "title": "Chat width", "section": "chat", "keywords": "column reading width narrow wide"},
  {"id": "chat-timestamp-format", "title": "Timestamp format", "section": "chat", "keywords": "time clock 12 24"},
  {"id": "chat-word-wrap", "title": "Word wrap", "section": "chat", "keywords": "line wrap scroll"},
  {"id": "chat-math-rendering", "title": "Render maths", "section": "chat", "keywords": "latex katex equations"},
  {"id": "chat-open-changes-after-large-turns", "title": "Open Changes after large turns", "section": "chat", "keywords": "diff panel auto"},
  {"id": "chat-context-window-indicator", "title": "Context window indicator", "section": "chat", "keywords": "composer meter token usage"},
  {"id": "chat-keep-checkout-and-branch-visible", "title": "Keep checkout and branch visible", "section": "chat", "keywords": "folder path composer"},
  {"id": "chat-show-skills-in-the-slash-menu", "title": "Show skills in the slash menu", "section": "chat", "keywords": "commands autocomplete"},
  {"id": "chat-send-shortcut", "title": "Send shortcut", "section": "chat", "keywords": "enter key submit"},
  {"id": "chat-while-a-turn-runs-enter", "title": "While a turn runs, Enter", "section": "chat", "keywords": "queue steer interrupt"},
  {"id": "chat-default-access-mode", "title": "Default access mode", "section": "chat", "keywords": "permissions approval trust"},
  {"id": "chat-show-answers", "title": "Show answers", "section": "chat", "keywords": "streaming response output"},
  {"id": "chat-warm-next-turn", "title": "Warm the next turn", "section": "chat", "keywords": "prewarm process claude start early"},
  {"id": "chat-snooze-until-limits-reset", "title": "Snooze until limits reset", "section": "chat", "keywords": "rate limit pause wait"},
  {"id": "chat-resume-after-usage-limits", "title": "Resume after usage limits", "section": "chat", "keywords": "rate limit continue auto"},
  {"id": "source-control-writing-style", "title": "Writing style", "section": "source-control", "keywords": "git commit message description"},
  {"id": "source-control-pr-templates", "title": "Use PR / MR templates", "section": "source-control", "keywords": "pull request merge request template follow change request templates"},
  {"id": "source-control-coauthor-attribution", "title": "Agent attribution", "section": "source-control", "keywords": "co-author co-authored-by attribution trailer credits remove agent credits on merge commit pull request issue"},
  {"id": "source-control-automatic-pull", "title": "Automatically pull", "section": "source-control", "keywords": "git auto pull fetch sync branch"},
  {"id": "source-control-merge-method", "title": "Merge method", "section": "source-control", "keywords": "pull request squash rebase merge"},
  {"id": "source-control-open-pull-request-links-here", "title": "Open pull request links here", "section": "source-control", "keywords": "pull request browser app host"},
  {"id": "source-control-poll-pull-requests", "title": "Poll pull requests in the background", "section": "source-control", "keywords": "pull request linked poll network refresh"},
  {"id": "source-control-review-guides", "title": "Review guides", "section": "source-control", "keywords": "pull request walkthrough checklist guide instructions guide model review model"},
  {"id": "general-new-threads-start-in", "title": "New threads start in", "section": "general", "keywords": "folder directory workspace copy"},
  {"id": "source-control-start-from-origin", "title": "Start from origin", "section": "source-control", "keywords": "worktree worktrees remote branch"},
  {"id": "source-control-submodules", "title": "Submodules", "section": "source-control", "keywords": "worktree worktrees git submodule"},
  {"id": "source-control-branch-naming", "title": "Branch naming", "section": "source-control", "keywords": "worktree worktrees semantic static custom"},
  {"id": "source-control-branch-prefix", "title": "Branch prefix", "section": "source-control", "keywords": "worktree worktrees"},
  {"id": "source-control-branch-name-instructions", "title": "Branch name instructions", "section": "source-control", "keywords": "worktree worktrees"},
  {"id": "source-control-automatic-worktree-cleanup", "title": "Automatic worktree cleanup", "section": "source-control", "keywords": "worktree worktrees settled merged unchanged cleanup"},
  {"id": "source-control-delete-settled-worktrees", "title": "Delete settled worktrees", "section": "source-control", "keywords": "worktree worktrees remove disk cleanup"},
  {"id": "source-control-repository-access", "title": "Repository access", "section": "source-control", "keywords": "check host Azure DevOps Forgejo automatic detection account override"},
  {"id": "source-control-issue-trackers", "title": "Issue trackers", "section": "source-control", "keywords": "linear jira github tracker token api"},
  {"id": "appearance-interface-size", "title": "Interface scale", "section": "appearance", "keywords": "zoom text scale size"},
  {"id": "appearance-chat-size", "title": "Chat size", "section": "appearance", "keywords": "font text message size"},
  {"id": "appearance-code-size", "title": "Code size", "section": "appearance", "keywords": "font text diff size"},
  {"id": "appearance-terminal-size", "title": "Terminal size", "section": "appearance", "keywords": "font text console size"},
  {"id": "appearance-interface-font", "title": "Interface font", "section": "appearance", "keywords": "typeface family ui"},
  {"id": "appearance-code-font", "title": "Code font", "section": "appearance", "keywords": "typeface monospace family"},
  {"id": "appearance-theme", "title": "Theme", "section": "appearance", "keywords": "system dark light dim mode colour color"},
  {"id": "appearance-wrap-titles", "title": "Wrap long chat titles", "section": "appearance", "keywords": "sidebar density compact multiline"},
  {"id": "appearance-contrast", "title": "Contrast", "section": "appearance", "keywords": "high borders readability"},
  {"id": "maintenance-default-theme", "title": "Default theme", "section": "maintenance", "keywords": "this device remote viewer theme"},
  {"id": "maintenance-environment-icon", "title": "Environment icon", "section": "maintenance", "keywords": "this device remote viewer icon"},
  {"id": "threads-group-by-project", "title": "Group threads by project", "section": "threads"},
  {"id": "threads-add-a-preset", "title": "Add a preset", "section": "threads"},
  {"id": "threads-settle-idle-threads", "title": "Settle idle threads", "section": "threads"},
  {"id": "threads-settle-on-merge", "title": "Settle on merge", "section": "threads"},
  {"id": "threads-keep-pull-requests", "title": "Keep threads with open pull requests", "section": "threads"},
  {"id": "threads-title-instructions", "title": "Title instructions", "section": "threads"},
  {"id": "threads-name-new-threads", "title": "Name new threads automatically", "section": "threads"},
  {"id": "threads-recover-context", "title": "Recover context automatically", "section": "threads", "keywords": "host trigger compaction context recovery memory summarize"},
  {"id": "threads-text-generators", "title": "Text generators", "section": "threads"},
  {"id": "secrets-terminal-blocks", "title": "Terminal blocks", "section": "secrets"},
  {"id": "secrets-projects-off", "title": "Projects with redaction off", "section": "secrets", "keywords": "what agents read mask redact"},
  {"id": "maintenance-traces", "title": "Traces", "section": "maintenance"},
  {"id": "maintenance-metrics", "title": "Metrics", "section": "maintenance"},
  {"id": "maintenance-logs", "title": "Logs", "section": "maintenance"},
  {"id": "crew-free-disk-space", "title": "Free disk space Crew needs", "section": "crew", "keywords": "storage minimum GB worktrees"},
  {"id": "maintenance-browser-artifacts-days", "title": "Delete old browser artifacts", "section": "maintenance"},
  {"id": "maintenance-logs-days", "title": "Delete old rotated logs", "section": "maintenance"},
  {"id": "maintenance-run-the-rules", "title": "Delete now", "section": "maintenance"},
  {"id": "maintenance-database", "title": "Database", "section": "maintenance"},
  {"id": "maintenance-check-for-updates", "title": "Check for updates", "section": "maintenance"},
  {"id": "maintenance-app-update-mode", "title": "Update mode", "section": "maintenance", "keywords": "app updates automatic notify check manual off background checks update app restart about"},
  { id: "maintenance-reset-app-data", title: "Reset app data", section: "maintenance", keywords: "reset wipe erase factory fresh start clear all data danger" },
  {"id": "projects-default-model", "title": "Default model", "section": "projects", "keywords": "provider model automatic inheritance"},
  {"id": "projects-effort-and-options", "title": "Effort and options", "section": "projects", "keywords": "effort reasoning options service tier speed"},
  {"id": "projects-fallback-model", "title": "Fallback model", "section": "projects", "keywords": "backup model unavailable"},
  {"id": "general-command-line-tool", "title": "Command line tool", "section": "general", "desktopOnly": true, "availability": "cli"},
  {"id": "appearance-dark-theme", "title": "Dark theme", "section": "appearance", "keywords": "preset palette scheme"},
  {"id": "appearance-light-theme", "title": "Light theme", "section": "appearance", "keywords": "preset palette scheme"},
  {"id": "general-accessibility", "title": "Accessibility", "section": "general", "desktopOnly": true, "availability": "accessibility"},
  {"id": "general-screen-recording", "title": "Screen Recording", "section": "general", "desktopOnly": true, "availability": "screen_recording"},
  { id: "appearance-panel-animations", title: "Reduce motion", section: "appearance", keywords: "motion reduce animations panel slide speed" },
];

const LEGACY_LABEL_ALIASES: Record<string, string> = {
  "threads-continue-after-update": "maintenance-continue-after-update",
};

export function settingsLabel(id: string): string {
  const resolved = LEGACY_LABEL_ALIASES[id] ?? id;
  const item = SETTINGS.find((entry) => entry.id === resolved);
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
