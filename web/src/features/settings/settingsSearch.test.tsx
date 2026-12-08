import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { useConnection } from "../../product/state/connection";
import { useRoute } from "../../product/state/route";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";
import { SETTINGS, searchSettings } from "./settingsSearch";

afterEach(() => {
  useConnection.setState({ crewPreview: false });
  vi.restoreAllMocks();
});

it("s-search: finds a specific label regardless of word order and excludes desktop controls on web", () => {
  expect(searchSettings("prefix BRANCH", false).map((item) => item.title)).toEqual(["Branch prefix"]);
  expect(searchSettings("command line tool", false)).toEqual([]);
  expect(searchSettings("command line tool", true)).toHaveLength(1);
  expect(searchSettings("  ", true)).toEqual([]);
  expect(searchSettings("browser profiles", false).map((item) => item.section)).toEqual(["browser"]);
  expect(searchSettings("Accessibility", true, new Set(["cli"]))).toEqual([]);
  expect(searchSettings("Accessibility", true, new Set(["accessibility"]))).toHaveLength(1);
  expect(searchSettings("App updates", true, new Set())).toEqual([]);
  expect(searchSettings("Worktree location", true)).toEqual([]);
  expect(searchSettings("free disk space", false).map((item) => item.section)).toEqual(["crew"]);
  expect(new Set(SETTINGS.map((item) => item.id)).size).toBe(SETTINGS.length);
});

it("finds the macOS-only quit confirmation on macOS and nowhere else", () => {
  expect(searchSettings("quit confirmation", true, undefined, true).map((item) => item.id)).toEqual(["general-quit-confirmation"]);
  expect(searchSettings("quit confirmation", true, undefined, false)).toEqual([]);
  expect(searchSettings("quit confirmation", true)).toEqual([]);
});

it("finds Font smoothing on a Mac client", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  expect(searchSettings("font smoothing", true).map((item) => item.title)).toEqual(["Font smoothing"]);
});

it("leaves Font smoothing out on a Windows client", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  expect(searchSettings("font smoothing", true)).toEqual([]);
});

it("finds Font smoothing through the Mac user agent when navigator.platform is empty", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("");
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X)");
  expect(searchSettings("font smoothing", true).map((item) => item.title)).toEqual(["Font smoothing"]);
});

it("leaves Font smoothing out for an iPhone user agent that says like Mac OS X", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("");
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)");
  expect(searchSettings("font smoothing", true)).toEqual([]);
});

it("finds Open links from other apps here on a Mac client", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  expect(searchSettings("links from other apps", true).map((item) => item.id)).toEqual(["chat-open-links-from-other-apps"]);
});

it("leaves Open links from other apps here out on a Windows client", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  expect(searchSettings("links from other apps", true)).toEqual([]);
});

it("navigates from an exact result to an asynchronously loaded row", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  function Harness() {
    const route = useRoute();
    return <SettingsPage section={route.name === "settings" ? route.section : null} onClose={() => undefined} />;
  }
  render(<Harness />);
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Branch prefix");
  await user.click(screen.getByRole("link", { name: "Branch prefix · Worktrees" }));
  const control = await screen.findByRole("textbox", { name: "Branch prefix" });
  await waitFor(() => expect(control.closest(".setting-line")).toHaveFocus());
  await user.clear(screen.getByRole("searchbox", { name: "Search settings" }));
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "unmatched setting");
  expect(screen.getByRole("status")).toHaveTextContent("No settings found");
});

it("finds settings using plain-English keywords without adding false matches", () => {
  expect(searchSettings("cookies", false).map((item) => item.id)).toEqual(["browser-profiles"]);
  expect(searchSettings("sleep power", false).map((item) => item.id)).toEqual(["general-keep-the-computer-awake-during-runs"]);
  expect(searchSettings("Worktree location", true)).toEqual([]);
});

it("indexes Reset app data under maintenance by reset, wipe, and factory keywords", () => {
  for (const query of ["reset", "wipe", "factory"]) {
    const matches = searchSettings(query, false);
    expect(matches.some((item) => item.id === "maintenance-reset-app-data" && item.section === "maintenance" && item.title === "Reset app data"), query).toBe(true);
  }
});

it("auto-expands the Advanced disclosure in General when navigating from search to Crew turn budget", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  function Harness() {
    const route = useRoute();
    return <SettingsPage section={route.name === "settings" ? route.section : null} onClose={() => undefined} />;
  }
  render(<Harness />);
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Crew turn budget");
  await user.click(screen.getByRole("link", { name: "Crew turn budget · General" }));
  const row = await waitFor(() => {
    const element = document.getElementById("general-crew-turn-budget");
    expect(element).not.toBeNull();
    return element!;
  });
  await waitFor(() => {
    const advButton = row.closest(".set-adv")?.querySelector("button[aria-expanded]");
    expect(advButton).toHaveAttribute("aria-expanded", "true");
    expect(row).toHaveFocus();
  });
});

it("auto-expands the Advanced toggle in .settings-nav when navigating from search to Branch prefix", async () => {
  const user = userEvent.setup();
  installMockFetch();
  window.location.hash = "#/settings/general";
  function Harness() {
    const route = useRoute();
    return <SettingsPage section={route.name === "settings" ? route.section : null} onClose={() => undefined} />;
  }
  render(<Harness />);
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Branch prefix");
  await user.click(screen.getByRole("link", { name: "Branch prefix · Worktrees" }));
  await waitFor(() => {
    const navToggle = document.querySelector(".settings-nav button[aria-expanded]");
    expect(navToggle).toHaveAttribute("aria-expanded", "true");
  });
});

it("indexes all 9 Settings → Crew rows while keeping general-crew-turn-budget and crew-free-disk-space", () => {
  const expected: readonly [string, string][] = [
    ["Default new thread mode", "crew-default-new-thread-mode"],
    ["Auto-setup new projects", "crew-auto-setup-new-projects"],
    ["Bot face animations", "crew-bot-face-animations"],
    ["Default team template", "crew-default-team-template"],
    ["Per-project teams", "crew-per-project-teams"],
    ["Max parallel bots", "crew-max-parallel-bots"],
    ["Turn limit per task", "crew-turn-limit-per-task"],
    ["Clean up bot worktrees", "crew-clean-up-bot-worktrees"],
    ["Sub-bot delegation", "crew-sub-bot-delegation"],
  ];
  for (const [query, id] of expected) {
    const matches = searchSettings(query, false);
    expect(matches.some((item) => item.id === id && item.section === "crew")).toBe(true);
  }
  expect(searchSettings("Crew turn budget", false).map((item) => item.id)).toContain("general-crew-turn-budget");
  expect(searchSettings("Free disk space Crew needs", false).map((item) => item.id)).toEqual(["crew-free-disk-space"]);
});

it("hides Crew settings search results in SettingsPage while Crew Preview is off", async () => {
  const user = userEvent.setup();
  installMockFetch();
  useConnection.setState({ crewPreview: false });
  window.location.hash = "#/settings/general";
  function Harness() {
    const route = useRoute();
    return <SettingsPage section={route.name === "settings" ? route.section : null} onClose={() => undefined} />;
  }
  render(<Harness />);
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Max parallel bots");
  expect(screen.getByRole("status")).toHaveTextContent("No settings found");
});

it("opens Settings → Crew and auto-expands CrewAdvancedGroup when picking an Advanced Crew setting", async () => {
  const user = userEvent.setup();
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  window.location.hash = "#/settings/general";
  function Harness() {
    const route = useRoute();
    return <SettingsPage section={route.name === "settings" ? route.section : null} onClose={() => undefined} />;
  }
  render(<Harness />);
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Max parallel bots");
  await user.click(screen.getByRole("link", { name: "Max parallel bots · Crew" }));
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
