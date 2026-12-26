import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { useConnection } from "../../product/state/connection";
import { useRoute } from "../../product/state/route";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";
import { SETTINGS, searchSettings } from "./settingsSearch";

function Harness() {
  const route = useRoute();
  return <SettingsPage section={route.name === "settings" ? route.section : null} onClose={() => undefined} />;
}

afterEach(() => {
  useConnection.setState({ crewPreview: false });
  vi.restoreAllMocks();
});

it("s-search: finds a specific label regardless of word order and excludes desktop controls on web", () => {
  expect(searchSettings("prefix BRANCH", false).map((item) => item.title)).toEqual(["Branch prefix"]);
  expect(searchSettings("command line tool", false)).toEqual([]);
  expect(searchSettings("command line tool", true)).toHaveLength(1);
  expect(searchSettings("  ", true)).toEqual([]);
  expect(searchSettings("context window indicator", false).map((item) => item.section)).toEqual(["general"]);
  expect(searchSettings("Accessibility", true, new Set(["cli"]))).toEqual([]);
  expect(searchSettings("Accessibility", true, new Set(["accessibility"]))).toHaveLength(1);
  expect(searchSettings("App updates", true, new Set()).map((item) => item.id)).toEqual(["maintenance-app-update-mode"]);
  expect(searchSettings("Worktree location", true)).toEqual([]);
  expect(searchSettings("free disk space", false).map(item => item.id)).toEqual(["crew-free-disk-space"]);
  expect(new Set(SETTINGS.map((item) => item.id)).size).toBe(SETTINGS.length);
});

it("finds common task names across all eight sections as the first result", () => {
  for (const [query, target] of [
    ["mute notifications", "general-thread-notifications"],
    ["bot voice language", "crew-default-team-template"],
    ["git branch prefix", "source-control-branch-prefix"],
    ["clean up old worktrees", "source-control-automatic-worktree-cleanup"],
    ["gitlab account", "source-control-repository-access"],
    ["default project folder", "projects-base-directory"],
    ["voice shortcut", "maintenance-shortcuts"],
    ["full access", "chat-default-access-mode"],
    ["environment variables", "secrets-vault"],
    ["log retention", "maintenance-logs-days"],
  ] as const) {
    expect(searchSettings(query, false)[0]?.id, query).toBe(target);
  }
});

it("finds the macOS-only quit confirmation on macOS and nowhere else", () => {
  expect(searchSettings("quit confirmation", true, undefined, true).map((item) => item.id)).toEqual(["general-quit-confirmation"]);
  expect(searchSettings("quit confirmation", true, undefined, false)).toEqual([]);
  expect(searchSettings("quit confirmation", true)).toEqual([]);
});

it("excludes removed Appearance bloat and theme-editor token entries from search", () => {
  for (const retired of ["font smoothing", "show sidebar", "effort display", "environment identification", "button text"]) {
    expect(searchSettings(retired, true), retired).toEqual([]);
  }
  expect(SETTINGS.some((item) => item.id.startsWith("appearance-color-"))).toBe(false);
  expect(searchSettings("interface scale", false).map((item) => item.id)).toContain("appearance-interface-size");
  expect(searchSettings("reduce motion", false).map((item) => item.id)).toContain("appearance-panel-animations");
});

it("navigates from an exact result to an asynchronously loaded row", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Branch prefix");
  await user.click(screen.getByRole("option", { name: "Branch prefix · Providers & Models" }));
  const control = await screen.findByRole("textbox", { name: "Branch prefix" });
  await waitFor(() => expect(control.closest(".setting-line")).toHaveFocus());
  await user.clear(screen.getByRole("combobox", { name: "Search settings" }));
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "unmatched setting");
  expect(within(screen.getByRole("listbox", { name: "Search results" })).getByRole("status")).toHaveTextContent("No settings found");
});

it("finds settings using plain-English keywords without adding false matches", () => {
  expect(searchSettings("composer meter", false).map((item) => item.id)).toEqual(["chat-context-window-indicator"]);
  expect(searchSettings("sleep power", false).map((item) => item.id)).toEqual(["general-keep-the-computer-awake-during-runs"]);
  expect(searchSettings("Worktree location", true)).toEqual([]);
});

it("indexes Reset app data under maintenance by reset, wipe, and factory keywords", () => {
  for (const query of ["reset", "wipe", "factory"]) {
    const matches = searchSettings(query, false);
    expect(matches.some((item) => item.id === "maintenance-reset-app-data" && item.section === "maintenance" && item.title === "Reset app data"), query).toBe(true);
  }
});

it("auto-expands the Advanced disclosure in Crew when navigating from search to Crew turn budget", async () => {
  const user = userEvent.setup();
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  await useWorkspace.getState().refreshEngines();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Crew turn budget");
  await user.click(screen.getByRole("option", { name: "Crew turn budget · Crew & Bots" }));
  const row = await waitFor(() => {
    const element = document.getElementById("crew-turn-budget");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    const advButton = row.closest(".crew-adv")?.querySelector("button[aria-expanded]");
    expect(advButton).toHaveAttribute("aria-expanded", "true");
    expect(row).toHaveFocus();
  });
});

it("matches PR as an initialism, shows the full path and highlights the selected row without editing it", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/providers";
  render(<SettingsPage section="providers" onClose={() => undefined} />);
  const search = screen.getByRole("combobox", { name: "Search settings" });
  await user.type(search, "PR");
  const results = within(screen.getByLabelText("Search results"));
  expect(results.queryByText("Project grouping")).toBeNull();
  const link = results.getByRole("option", { name: "Open pull request links here · Providers & Models" });
  expect(link).toHaveTextContent("Workspace › Providers & Models");
  const row = document.getElementById("source-control-open-pull-request-links-here")!;
  const original = row.querySelector('[aria-checked="true"]');
  await user.click(link);
  await waitFor(() => expect(row).toHaveFocus());
  expect(row).toHaveAttribute("data-anchored", "true");
  expect(row.querySelector('[aria-checked="true"]')).toBe(original);
  expect(search).toHaveValue("");
  await user.keyboard("{Tab}");
  expect(row).not.toHaveAttribute("data-anchored");
});

it("finds Keybindings by shortcut and Crew & Bots by bot", async () => {
  const user = userEvent.setup();
  installMockFetch();
  render(<SettingsPage section="general" onClose={() => undefined} />);
  const search = screen.getByRole("combobox", { name: "Search settings" });
  await user.type(search, "shortcut");
  expect(within(screen.getByLabelText("Search results")).getByRole("option", { name: "Keybindings" })).toBeVisible();
  await user.keyboard("{Escape}");
  expect(search).toHaveValue("");
  await user.type(search, "bot");
  expect(within(screen.getByLabelText("Search results")).getByRole("option", { name: "Crew & Bots" })).toBeVisible();
});

it("indexes Crew rows including Free disk space Crew needs under crew and keeps the turn budget in General", () => {
  const expected: readonly [string, string][] = [
    ["Default mode for new threads", "crew-default-new-thread-mode"],
    ["Auto-setup new projects", "crew-auto-setup-new-projects"],
    ["Bot face animations", "crew-bot-face-animations"],
    ["Default bot face style", "crew-default-bot-face-style"],
    ["Default team template", "crew-default-team-template"],
    ["Per-project teams", "crew-per-project-teams"],
    ["Max parallel bots", "crew-max-parallel-bots"],
    ["Clean up bot worktrees", "crew-clean-up-bot-worktrees"],
    ["Review capacity", "crew-review-capacity"],
    ["Use lessons", "crew-use-lessons"],
    ["Free disk space Crew needs", "crew-free-disk-space"],
  ];
  for (const [query, id] of expected) {
    const matches = searchSettings(query, false);
    expect(matches.some((item) => item.id === id && item.section === "crew")).toBe(true);
  }
  expect(searchSettings("Crew turn budget", false).map((item) => item.id)).toContain("crew-turn-budget");
  expect(searchSettings("Free disk space Crew needs", false).map(item => item.section)).toEqual(["crew"]);
});

it("keeps Crew settings searchable in SettingsPage across the 7-tab navigation", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Max parallel bots");
  expect(screen.getByRole("option", { name: "Max parallel bots · Crew & Bots" })).toBeVisible();
});

it("indexes the missing settings keywords and drops the removed idle-compaction row", () => {
  const expected: readonly [string, string][] = [
    ["wake ceiling", "crew-chief-wake-ceiling"],
    ["default model", "projects-default-model"],
    ["fallback model", "projects-fallback-model"],
    ["effort", "projects-effort-and-options"],
    ["poll pull requests", "source-control-poll-pull-requests"],
    ["pr templates", "source-control-pr-templates"],
    ["agent attribution", "source-control-coauthor-attribution"],
    ["guide model", "source-control-review-guides"],
    ["guide instructions", "source-control-review-guides"],
    ["saved login", "providers-prefer-saved-login"],
    ["title instructions", "chat-name-new-threads"],
    ["context window indicator", "chat-context-window-indicator"],
    ["app updates", "maintenance-app-update-mode"],
    ["continue threads after an update", "maintenance-continue-after-update"],
    ["triage a problem", "maintenance-triage"],
    ["default theme", "maintenance-default-theme"],
    ["environment icon", "maintenance-environment-icon"],
    ["recover context", "chat-recover-context"],
    ["device notifications", "crew-device-notifications"],
  ];
  for (const [query, id] of expected) {
    expect(searchSettings(query, false).map((item) => item.id), query).toContain(id);
  }
  expect(searchSettings("warm next turn", false)).toEqual([]);
  for (const retired of [
    "Compact idle threads",
    "Diff view",
    "Ignore whitespace changes",
    "Show answers",
    "Render maths",
    "Timestamp format",
    "Keep checkout and branch visible",
    "Show skills in the slash menu",
    "Group threads by project",
    "Add a preset",
    "Text generators",
    "Turn limit per task",
    "Execution policy",
    "Finite",
  ]) {
    expect(searchSettings(retired, false), retired).toEqual([]);
  }
});

it("opens Settings → Crew and auto-expands CrewAdvancedGroup when picking an Advanced Crew setting", async () => {
  const user = userEvent.setup();
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  await useWorkspace.getState().refreshEngines();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Max parallel bots");
  await user.click(screen.getByRole("option", { name: "Max parallel bots · Crew & Bots" }));
  const row = await waitFor(() => {
    const element = document.getElementById("crew-max-parallel-bots");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    const advButton = row.closest(".crew-adv")?.querySelector("button[aria-expanded]");
    expect(advButton).toHaveAttribute("aria-expanded", "true");
    expect(row).toHaveFocus();
  });
});

it.each([
  ["Chief communication", "Chief communication · Crew & Bots", "crew-chief-communication"],
  ["Service & diagnostics", "Service & diagnostics · System", "maintenance-diagnostics"],
  ["Poll pull requests", "Poll pull requests in the background · Providers & Models", "source-control-poll-pull-requests"],
  ["Prefer saved logins", "Prefer saved logins · Providers & Models", "providers-prefer-saved-login"],
  ["Device notifications", "Device notifications · Crew & Bots", "crew-device-notifications"],
  ["Delete settled worktrees", "Delete settled worktrees · Providers & Models", "source-control-delete-settled-worktrees"],
])("search result for %s lands on its row anchor", async (query, linkName, id) => {
  const user = userEvent.setup();
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  await useWorkspace.getState().refreshEngines();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), query);
  await user.click(screen.getByRole("option", { name: linkName }));
  const row = await waitFor(() => {
    const element = document.getElementById(id);
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    expect(row).toHaveFocus();
    expect(row).toHaveAttribute("data-anchored", "true");
  });
  const toggle = row.closest(".set-adv")?.querySelector("button[aria-expanded]");
  if (toggle) expect(toggle).toHaveAttribute("aria-expanded", "true");
});

it("offers agent and bot aliases for Crew & Bots", async () => {
  const user = userEvent.setup();
  installMockFetch();
  await useWorkspace.getState().refreshEngines();
  window.location.hash = "#/settings/general";
  render(<SettingsPage section="general" onClose={() => undefined} />);
  const search = screen.getByRole("combobox", { name: "Search settings" });
  for (const term of ["agent", "agents", "bots"]) {
    await user.clear(search);
    await user.type(search, term);
    expect(within(screen.getByLabelText("Search results")).getByRole("option", { name: "Crew & Bots" })).toBeVisible();
  }
  await user.clear(search);
  await user.type(search, "agent animations");
  expect(screen.getByRole("option", { name: "Bot face animations · Crew & Bots" })).toHaveAttribute("href", "#/settings/crew");
});

it("keeps Crew usable while explaining an unknown nested path", async () => {
  installMockFetch().reset("crew");
  useConnection.setState({ crewPreview: true });
  window.location.hash = "#/settings/crew/retired-view";
  render(<SettingsPage section="crew" onClose={() => undefined} />);
  expect(await screen.findByText(/This Crew page is unavailable/)).toBeVisible();
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Crew & Bots");
});

it("replaces the nav list in place while searching and scopes results to Settings (no duplicate Open workspace section)", async () => {
  installMockFetch();
  const user = userEvent.setup();
  const { container } = render(<SettingsPage section="general" onClose={() => undefined} />);
  expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();

  // Searching "archive" matches a Settings row and replaces the sidebar nav cleanly without an Open › Archive row.
  const search = screen.getByRole("combobox", { name: "Search settings" });
  await user.type(search, "archive");
  expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
  expect(container.querySelector('.settings-search-wrap[data-searching="true"]')).not.toBeNull();
  expect(container.querySelector('.settings-search-menu a[aria-label="Archive"]')).toBeNull();
  expect(screen.queryByText("Open")).toBeNull();

  // Zero Settings matches guide the user to Command Palette (⌘K) instead of duplicating the sidebar.
  await user.clear(search);
  await user.type(search, "plugins");
  expect(screen.getByRole("status")).toHaveTextContent(/No settings found/);
  expect(screen.getByRole("status")).toHaveTextContent(/⌘K|Ctrl\+K/);

  // Clearing search restores the Settings nav list.
  await user.clear(search);
  expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
});

it("focuses top-level Contrast and auto-expands Fonts & code size when navigating from search to Interface font", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Contrast");
  await user.click(screen.getByRole("option", { name: "Contrast · General" }));
  const contrastRow = await waitFor(() => {
    const element = document.getElementById("appearance-contrast");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => expect(contrastRow).toHaveFocus());

  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Interface font");
  await user.click(screen.getByRole("option", { name: "Interface font · General" }));
  const fontRow = await waitFor(() => {
    const element = document.getElementById("appearance-interface-font");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    const advButton = fontRow.closest(".set-adv")?.querySelector("button[aria-expanded]");
    expect(advButton).toHaveAttribute("aria-expanded", "true");
    expect(fontRow).toHaveFocus();
  });
});

it("auto-expands Advanced in Chat & Threads when navigating from search to Recover context automatically", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Recover context automatically");
  await user.click(screen.getByRole("option", { name: "Recover context automatically · General" }));
  const row = await waitFor(() => {
    const element = document.getElementById("chat-recover-context");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    const advButton = row.closest(".set-adv")?.querySelector("button[aria-expanded]");
    expect(advButton).toHaveAttribute("aria-expanded", "true");
    expect(row).toHaveFocus();
  });
});

it("auto-expands Automatic worktree cleanup and switches to Worktrees tab when navigating from search in All projects scope", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "Automatic worktree cleanup");
  await user.click(screen.getByRole("option", { name: "Automatic worktree cleanup · Providers & Models" }));
  const target = await waitFor(() => {
    const element = document.getElementById("source-control-automatic-worktree-cleanup");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    const advButton = target.closest(".set-adv")?.querySelector("button[aria-expanded]");
    expect(advButton).toHaveAttribute("aria-expanded", "true");
    expect(target).toHaveFocus();
  });
  expect(screen.getByRole("tab", { name: "Worktrees" })).toHaveAttribute("aria-selected", "true");
});

it("navigates Settings search results with ArrowDown, ArrowUp, and Enter while tracking active highlight", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  const search = screen.getByRole("combobox", { name: "Search settings" });
  expect(search).toHaveAttribute("aria-expanded", "false");
  await user.type(search, "notification");
  expect(search).toHaveAttribute("aria-expanded", "true");
  const menu = screen.getByRole("listbox", { name: "Search results" });
  const links = within(menu).getAllByRole("option");
  expect(links.length).toBeGreaterThanOrEqual(2);
  expect(links[0]).toHaveAttribute("data-active", "true");
  expect(links[0]).toHaveAttribute("aria-selected", "true");
  expect(search).toHaveAttribute("aria-activedescendant", links[0]!.id);

  await user.keyboard("{ArrowDown}");
  expect(links[0]).not.toHaveAttribute("data-active");
  expect(links[0]).toHaveAttribute("aria-selected", "false");
  expect(links[1]).toHaveAttribute("data-active", "true");
  expect(links[1]).toHaveAttribute("aria-selected", "true");
  expect(search).toHaveAttribute("aria-activedescendant", links[1]!.id);

  await user.keyboard("{ArrowUp}");
  expect(links[0]).toHaveAttribute("data-active", "true");
  expect(links[0]).toHaveAttribute("aria-selected", "true");
  expect(search).toHaveAttribute("aria-activedescendant", links[0]!.id);

  await user.keyboard("{ArrowDown}{Enter}");
  const secondTitle = links[1]!.getAttribute("aria-label")?.split(" · ")[0];
  const targetId = SETTINGS.find((item) => item.title === secondTitle)?.id ?? "";
  expect(targetId).toBe("crew-device-notifications");
  await waitFor(() => expect(document.getElementById(targetId)).toHaveFocus());
  expect(search).toHaveValue("");
});

it("resolves renamed section aliases and updated General/Projects/Keybindings search items", async () => {
  const user = userEvent.setup();
  installMockFetch();
  render(<SettingsPage section="general" onClose={() => undefined} />);
  const search = screen.getByRole("combobox", { name: "Search settings" });

  await user.type(search, "secrets");
  expect(within(screen.getByRole("listbox", { name: "Search results" })).getByRole("option", { name: "Vault" })).toHaveAttribute("href", "#/settings/secrets");

  await user.clear(search);
  await user.type(search, "engines");
  expect(within(screen.getByRole("listbox", { name: "Search results" })).getByRole("option", { name: "Providers & Models" })).toHaveAttribute("href", "#/settings/providers");

  expect(searchSettings("base directory", false).map((item) => item.id)).toEqual(["projects-base-directory"]);
  expect(searchSettings("quick launcher", true).map((item) => item.id)).toEqual(["keybindings-quick-launcher"]);
  expect(searchSettings("scheduled run alerts", false).map((item) => item.id)).toEqual(["general-scheduled-run-alerts"]);
  expect(searchSettings("in-app toasts", false).map((item) => item.id)).toEqual(["general-in-app-notifications"]);
  for (const removed of ["unpin confirmation", "archive confirmation", "delete confirmation", "details tab rows", "project grouping", "project order", "thread order", "working section", "git fetch interval", "provider health interval", "quiet time before"]) {
    expect(searchSettings(removed, true), removed).toEqual([]);
  }
});

it("opens the project folder setting and explains what happens to existing projects", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  render(<Harness />);
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), "default project folder");
  await user.click(screen.getByRole("option", { name: "Base directory · Projects" }));
  expect(await screen.findByText(/Existing projects stay where they are/)).toBeVisible();
  await waitFor(() => expect(document.getElementById("projects-base-directory")).toHaveFocus());
});
