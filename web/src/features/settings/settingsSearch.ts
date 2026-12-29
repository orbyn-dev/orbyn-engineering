import type { SettingsSection } from "../../product/state/route";

export interface SettingSearchItem {
  id: string;
  title: string;
  section: SettingsSection;
  keywords?: string;
  desktopOnly?: boolean;
  personOnly?: boolean;
  /** The row is drawn only on macOS, where its behaviour exists. */
  macosOnly?: boolean;
  availability?: "cli" | "accessibility";
}

/** Labels shared by the actual rows and search; dynamic records are not settings. */
export const SETTINGS: readonly SettingSearchItem[] = [
  {"id": "projects-actions", "title": "Actions", "section": "projects", "keywords": "commands scripts reusable"},
  {"id": "general-welcome-steps", "title": "Welcome steps", "section": "general"},
  {"id": "general-thread-notifications", "title": "Thread notifications", "section": "general", "keywords": "alerts sound ping mute silence"},
  {"id": "general-in-app-notifications", "title": "In-app toasts", "section": "general", "keywords": "in-app notifications toast popup alert pop up banner"},
  {"id": "general-scheduled-run-alerts", "title": "Scheduled run alerts", "section": "general", "keywords": "scheduled tasks runs notifications alerts"},
  {"id": "general-terminal-agents-waiting", "title": "Terminal agents waiting for you", "section": "general", "keywords": "bell chime alert idle"},
  {"id": "general-activity-profile", "title": "Activity profile", "section": "general", "keywords": "battery cpu refresh"},
  {"id": "general-connect-planner", "title": "Connect Orbyn Planner", "section": "general", "personOnly": true, "keywords": "planner connect token code connected apps link"},
  {"id": "providers-prefer-saved-login", "title": "Prefer saved logins", "section": "providers", "keywords": "api key credentials environment cli sign in login"},
  {"id": "crew-turn-budget", "title": "Crew turn budget", "section": "crew", "keywords": "limit max turns"},
  {"id": "crew-chief-communication", "title": "Chief communication", "section": "crew", "keywords": "chief of staff comms only standard activity updates"},
  {"id": "crew-default-new-thread-mode", "title": "Default mode for new threads", "section": "crew", "keywords": "chief of staff team solo default new thread mode"},
  {"id": "crew-auto-setup-new-projects", "title": "Auto-setup new projects", "section": "crew", "keywords": "chief of staff scan detect propose"},
  {"id": "crew-bot-face-animations", "title": "Bot face animations", "section": "crew", "keywords": "agent agents bots motion subtle expressive reduced"},
  {"id": "crew-default-bot-face-style", "title": "Default bot face style", "section": "crew", "keywords": "avatar face style mochi baby boss peek a boo cap hoodie doodle pixel ahoge"},
  {"id": "crew-default-team-template", "title": "Default team template", "section": "crew", "keywords": "roles agents bots chief of staff builder reviewer researcher provider model bot voice speed language per-bot editor"},
  {"id": "crew-per-project-teams", "title": "Per-project teams", "section": "crew", "keywords": "overrides repository setup custom"},
  {"id": "crew-max-parallel-bots", "title": "Max parallel bots", "section": "crew", "keywords": "agents concurrency workers limit advanced"},
  {"id": "crew-clean-up-bot-worktrees", "title": "Clean up bot worktrees", "section": "crew", "keywords": "worktree cleanup archive complete advanced"},
  {"id": "crew-chief-wake-ceiling", "title": "Chief wake ceiling", "section": "crew", "keywords": "crew chief wake ceiling limit safety advanced"},
  {"id": "crew-review-capacity", "title": "Review capacity", "section": "crew", "keywords": "review queue limit pause low priority advanced"},
  {"id": "crew-use-lessons", "title": "Use lessons", "section": "crew", "keywords": "lessons learned brief memory repository advanced"},
  {"id": "crew-device-notifications", "title": "Device notifications", "section": "crew", "keywords": "alerts questions approvals digest notifications"},
  {"id": "general-keep-the-computer-awake-during-runs", "title": "Keep the computer awake during runs", "section": "general", "keywords": "sleep power caffeine"},
  {"id": "providers-check-providers-for-updates", "title": "Check providers for updates", "section": "providers", "keywords": "upgrade version cli"},
  {"id": "maintenance-continue-after-update", "title": "Continue threads after an update", "section": "maintenance", "keywords": "resume threads restart update"},
  {"id": "projects-base-directory", "title": "Base directory", "section": "projects", "keywords": "folder projects path default location workspace root"},
  {"id": "general-quit-confirmation", "title": "Quit confirmation", "section": "general", "macosOnly": true, "keywords": "close exit shortcut"},
  {"id": "maintenance-shortcuts", "title": "Keyboard shortcuts", "section": "keybindings", "keywords": "shortcuts keybindings hotkeys dictate point and chat voice dictation keyboard bindings keymap"},
  {"id": "keybindings-quick-launcher", "title": "Quick launcher", "section": "keybindings", "desktopOnly": true, "keywords": "hotkey shortcut command palette"},
  {"id": "chat-import-history", "title": "Import history", "section": "general", "keywords": "threads conversations sessions claude codex"},
  {"id": "maintenance-diagnostics", "title": "Service & diagnostics", "section": "maintenance", "keywords": "compute server processes connection status requests"},
  {"id": "maintenance-triage", "title": "Triage a problem", "section": "maintenance", "keywords": "support bug report about troubleshooting"},
  {"id": "chat-chat-width", "title": "Chat width", "section": "general", "keywords": "column reading width narrow wide"},
  {"id": "chat-word-wrap", "title": "Word wrap", "section": "general", "keywords": "line wrap scroll"},
  {"id": "chat-open-changes-after-large-turns", "title": "Open Changes after large turns", "section": "general", "keywords": "diff panel auto"},
  {"id": "chat-context-window-indicator", "title": "Context window indicator", "section": "general", "keywords": "composer meter token usage"},
  {"id": "chat-send-shortcut", "title": "Send shortcut", "section": "general", "keywords": "enter key submit"},
  {"id": "chat-enter-while-running", "title": "Enter while running", "section": "general", "keywords": "while a turn runs queue steer interrupt"},
  {"id": "chat-default-access-mode", "title": "Default access mode", "section": "safety", "keywords": "permissions approval trust supervised full access approvals"},
  {"id": "chat-new-threads-start-in", "title": "New threads start in", "section": "safety", "keywords": "folder directory workspace copy worktree checkout"},
  {"id": "chat-name-new-threads", "title": "Name new threads automatically", "section": "general", "keywords": "threads titles auto title instructions prompt"},
  {"id": "chat-settle-idle-threads", "title": "Settle idle threads", "section": "general", "keywords": "threads auto settle inactive"},
  {"id": "chat-settle-on-merge", "title": "Settle on merge", "section": "general", "keywords": "threads pull request merged"},
  {"id": "chat-keep-pull-requests", "title": "Keep threads with open pull requests", "section": "general", "keywords": "threads settle pr open"},
  {"id": "chat-snooze-until-limits-reset", "title": "Snooze until limits reset", "section": "general", "keywords": "threads rate limit pause wait"},
  {"id": "chat-resume-after-usage-limits", "title": "Resume after usage limits", "section": "general", "keywords": "threads rate limit continue auto"},
  {"id": "chat-recover-context", "title": "Recover context automatically", "section": "general", "keywords": "threads host trigger compaction context recovery memory summarize"},
  {"id": "source-control-writing-style", "title": "Writing style", "section": "providers", "keywords": "git commit message description"},
  {"id": "source-control-pr-templates", "title": "Use PR / MR templates", "section": "providers", "keywords": "pull request merge request template follow change request templates"},
  {"id": "source-control-coauthor-attribution", "title": "Agent attribution", "section": "providers", "keywords": "co-author co-authored-by attribution trailer credits remove agent credits on merge commit pull request issue"},
  {"id": "source-control-automatic-pull", "title": "Automatically pull", "section": "providers", "keywords": "git auto pull fetch sync branch"},
  {"id": "source-control-merge-method", "title": "Merge method", "section": "providers", "keywords": "pull request squash rebase merge git default"},
  {"id": "source-control-open-pull-request-links-here", "title": "Open pull request links here", "section": "providers", "keywords": "pull request browser app host"},
  {"id": "source-control-poll-pull-requests", "title": "Poll pull requests in the background", "section": "providers", "keywords": "pull request linked poll network refresh"},
  {"id": "source-control-review-guides", "title": "Review guides", "section": "providers", "keywords": "pull request walkthrough checklist guide instructions guide model review model"},
  {"id": "source-control-start-from-origin", "title": "Start from origin", "section": "providers", "keywords": "worktree worktrees remote branch"},
  {"id": "source-control-submodules", "title": "Submodules", "section": "providers", "keywords": "worktree worktrees git submodule"},
  {"id": "source-control-branch-naming", "title": "Branch naming", "section": "providers", "keywords": "worktree worktrees semantic static custom"},
  {"id": "source-control-branch-prefix", "title": "Branch prefix", "section": "providers", "keywords": "worktree worktrees git"},
  {"id": "source-control-branch-name-instructions", "title": "Branch name instructions", "section": "providers", "keywords": "worktree worktrees"},
  {"id": "source-control-automatic-worktree-cleanup", "title": "Automatic worktree cleanup", "section": "providers", "keywords": "worktree worktrees settled merged unchanged cleanup git clean up prune old"},
  {"id": "source-control-delete-settled-worktrees", "title": "Delete settled worktrees", "section": "providers", "keywords": "worktree worktrees remove disk cleanup"},
  {"id": "source-control-repository-access", "title": "Repository access", "section": "providers", "keywords": "check host Azure DevOps Forgejo automatic detection account override git github gitlab bitbucket forge accounts authentication"},
  {"id": "source-control-issue-trackers", "title": "Issue trackers", "section": "providers", "keywords": "linear jira github tracker token api"},
  {"id": "appearance-interface-size", "title": "Interface scale", "section": "general", "keywords": "zoom text scale size"},
  {"id": "appearance-chat-size", "title": "Chat size", "section": "general", "keywords": "font text message size"},
  {"id": "appearance-code-size", "title": "Code size", "section": "general", "keywords": "font text diff size"},
  {"id": "appearance-terminal-size", "title": "Terminal size", "section": "general", "keywords": "font text console size"},
  {"id": "appearance-interface-font", "title": "Interface font", "section": "general", "keywords": "typeface family ui"},
  {"id": "appearance-code-font", "title": "Code font", "section": "general", "keywords": "typeface monospace family"},
  {"id": "appearance-theme", "title": "Theme", "section": "general", "keywords": "system dark light dim mode colour color"},
  {"id": "appearance-wrap-titles", "title": "Wrap long chat titles", "section": "general", "keywords": "sidebar density compact multiline"},
  {"id": "appearance-contrast", "title": "Contrast", "section": "general", "keywords": "high borders readability"},
  {"id": "maintenance-default-theme", "title": "Default theme", "section": "maintenance", "keywords": "this device remote viewer theme"},
  {"id": "maintenance-environment-icon", "title": "Environment icon", "section": "maintenance", "keywords": "this device remote viewer icon"},
  {"id": "secrets-vault", "title": "Local encrypted Vault", "section": "secrets", "keywords": "vault keychain encrypted env secret api token login contact passwords api keys credentials environment variables"},
  {"id": "secrets-terminal-blocks", "title": "Terminal blocks", "section": "secrets"},
  {"id": "secrets-projects-off", "title": "Projects with redaction off", "section": "secrets", "keywords": "what agents read mask redact"},
  {"id": "maintenance-traces", "title": "Traces", "section": "maintenance"},
  {"id": "maintenance-metrics", "title": "Metrics", "section": "maintenance"},
  {"id": "maintenance-logs", "title": "Logs", "section": "maintenance"},
  {"id": "crew-free-disk-space", "title": "Free disk space Crew needs", "section": "crew", "keywords": "storage minimum GB worktrees"},
  {"id": "maintenance-browser-artifacts-days", "title": "Delete old browser artifacts", "section": "maintenance"},
  {"id": "maintenance-logs-days", "title": "Delete old rotated logs", "section": "maintenance", "keywords": "storage retention cleanup"},
  {"id": "maintenance-run-the-rules", "title": "Delete now", "section": "maintenance"},
  {"id": "maintenance-database", "title": "Database", "section": "maintenance"},
  {"id": "maintenance-check-for-updates", "title": "Check for updates", "section": "maintenance"},
  {"id": "maintenance-app-update-mode", "title": "Update mode", "section": "maintenance", "keywords": "app updates automatic notify check manual off background checks update app restart about"},
  { id: "maintenance-reset-app-data", title: "Reset app data", section: "maintenance", keywords: "reset wipe erase factory fresh start clear all data danger" },
  {"id": "projects-default-model", "title": "Default model", "section": "providers", "keywords": "provider model automatic inheritance"},
  {"id": "projects-effort-and-options", "title": "Effort and options", "section": "providers", "keywords": "effort reasoning options service tier speed"},
  {"id": "projects-fallback-model", "title": "Fallback model", "section": "providers", "keywords": "backup model unavailable"},
  {"id": "general-command-line-tool", "title": "Command line tool", "section": "maintenance", "desktopOnly": true, "availability": "cli"},
  {"id": "appearance-dark-theme", "title": "Dark theme", "section": "general", "keywords": "preset palette scheme"},
  {"id": "appearance-light-theme", "title": "Light theme", "section": "general", "keywords": "preset palette scheme"},
  {"id": "general-accessibility", "title": "Accessibility", "section": "safety", "desktopOnly": true, "availability": "accessibility"},
  {"id": "general-screen-recording", "title": "Screen Recording", "section": "safety", "keywords": "point and chat snapshot snap shot screenshot screen capture permissions macos tcc"},
  {"id": "safety-protected-apps", "title": "Protected apps blocklist", "section": "safety", "keywords": "excluded apps blocklist password manager keychain"},
  {"id": "safety-guardrails", "title": "Safety guardrails", "section": "safety", "keywords": "wake ceiling stall crash loop panic abort"},
  { id: "appearance-panel-animations", title: "Reduce motion", section: "general", keywords: "motion reduce animations panel slide speed" },
  { id: "harness-status", title: "Orbyn Harness status", section: "providers", keywords: "orbyn harness built-in rust coding agent default model scope readiness status" },
  { id: "harness-providers", title: "Orbyn Harness API providers", section: "providers", keywords: "orbyn harness api key openai anthropic deepseek api gemini api openrouter ollama local model custom endpoint connect" },
  { id: "harness-coding-tools", title: "Coding tools verification", section: "providers", keywords: "orbyn harness verify coding tools tool probe file edits shell commands crew worker" },
];

export function settingsLabel(id: string): string {
  const item = SETTINGS.find((entry) => entry.id === id);
  if (!item) throw new Error(`Unknown setting: ${id}`);
  return item.title;
}

export function settingSearchId(section: SettingsSection, title: string): string | undefined {
  return SETTINGS.find((item) => item.section === section && item.title === title)?.id;
}

const SECTION_LABELS: Readonly<Record<SettingsSection, string>> = {
  general: "general", crew: "crew & bots", providers: "providers & models",
  projects: "projects", keybindings: "keybindings",
  safety: "permissions & safety", secrets: "vault", maintenance: "system",
};

const wordMatches = (text: string, word: string) =>
  text.includes(word) || ((word === "pr" || word === "prs") && text.includes("pull request"));

function matchRank(item: SettingSearchItem, title: string, query: string, words: readonly string[]): number {
  if (title === query) return 0;
  if (item.id === "general-screen-recording" && query === "point and chat") return 1;
  if (title.startsWith(query)) return 1;
  if (title.includes(query)) return 2;
  if (words.every((w) => wordMatches(title, w))) return 3;
  const sectionText = `${item.section} ${SECTION_LABELS[item.section]}`;
  if (sectionText.includes(query) || words.every((w) => wordMatches(sectionText, w))) return 4;
  return words.every((w) => wordMatches(`${title} ${sectionText}`, w)) ? 5 : 6;
}

/** `macos` is the platform the service reports, from `api.info()`: a macOS-only row is left out everywhere else. */
export function searchSettings(query: string, desktop: boolean, available?: ReadonlySet<SettingSearchItem["availability"]>, macos = false, person = desktop): readonly SettingSearchItem[] {
  const words = query.normalize("NFKC").toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  const normalized = words.join(" ");
  // A short initialism must not also match every occurrence of “project” and “provider”.
  const matched = SETTINGS.flatMap((item, index) => {
    if ((item.desktopOnly && !desktop) || (item.macosOnly && !macos) || (item.personOnly && !person)) return [];
    if (item.availability && available && !available.has(item.availability)) return [];
    const title = item.title.normalize("NFKC").toLocaleLowerCase();
    const keywords = (item.keywords ?? "").normalize("NFKC").toLocaleLowerCase();
    const haystack = `${title} ${keywords} ${item.section}`;
    const ok = words.every((w) => (w === "pr" || w === "prs" ? title.includes("pull request") || keywords.includes("pull request") : haystack.includes(w)));
    return ok ? [{ item, index, rank: matchRank(item, title, normalized, words) }] : [];
  });
  matched.sort((a, b) => a.rank - b.rank || a.index - b.index);
  return matched.map((entry) => entry.item);
}
