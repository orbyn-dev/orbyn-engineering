import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../mock/issues";
import { SETTINGS_SECTIONS, useRoute, type SettingsSection } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { setIssuesApi } from "../issues/api";
import { useQuickLauncher } from "../launcher/runtime";
import { DEFAULT_QUICK_LAUNCHER_SHORTCUT } from "../launcher/types";
import { SettingsPage } from "./SettingsPage";
import { SETTINGS, searchSettings } from "./settingsSearch";

function RoutedSettings() {
  const route = useRoute();
  return <SettingsPage section={route.name === "settings" ? route.section : null} row={route.name === "settings" ? route.row : undefined} onClose={() => undefined} />;
}

afterEach(() => {
  setIssuesApi(null);
  useUi.getState().setPrefs({ theme: "dark" });
  useQuickLauncher.setState({ status: "idle", state: null, errorMessage: null });
  window.location.hash = "";
  vi.restoreAllMocks();
});

describe("Settings search ranking, anchor integrity, and Providers copy", () => {
  it("ranks exact title, prefix, title substring, section, and keyword matches in priority order", () => {
    const defaultModel = searchSettings("Default model", false).map((i) => i.id);
    expect(defaultModel[0]).toBe("projects-default-model");
    expect(defaultModel).toContain("crew-default-team-template");

    const theme = searchSettings("Theme", false).map((i) => i.id);
    expect(theme[0]).toBe("appearance-theme");
    expect(theme.slice(1, 4)).toEqual(expect.arrayContaining(["appearance-dark-theme", "appearance-light-theme", "maintenance-default-theme"]));

    const safety = searchSettings("Safety", false).map((i) => i.id);
    expect(safety[0]).toBe("safety-guardrails");
    expect(safety.indexOf("safety-protected-apps")).toBeLessThan(safety.indexOf("crew-chief-wake-ceiling"));

    const notifications = searchSettings("notification", false).map((i) => i.id);
    expect(notifications.slice(0, 2)).toEqual(["general-thread-notifications", "crew-device-notifications"]);
    expect(notifications.indexOf("crew-device-notifications")).toBeLessThan(notifications.indexOf("general-in-app-notifications"));
  });

  it.each([
    ["Actions", "Actions · System & Shortcuts", "projects-actions", false],
    ["Chief wake ceiling", "Chief wake ceiling · Crew & Bots", "crew-chief-wake-ceiling", false],
    ["Issue trackers", "Issue trackers · Providers & Models", "source-control-issue-trackers", false],
    ["Issue trackers", "Issue trackers · Providers & Models", "source-control-issue-trackers", true],
    ["Screen Recording", "Screen Recording · Permissions & Safety", "general-screen-recording", false],
  ])("navigates from search for %s (trackers=%s) to a visible, uncollapsed, focused anchor", async (query, optionLabel, id, withTrackers) => {
    const user = userEvent.setup();
    installMockFetch();
    if (withTrackers) setIssuesApi(createIssuesMock());
    await useWorkspace.getState().refreshAll();
    await useWorkspace.getState().refreshEngines();
    window.location.hash = withTrackers ? "#/settings/providers" : "#/settings/general";
    render(<RoutedSettings />);
    await user.type(screen.getByRole("combobox", { name: "Search settings" }), query);
    const option = screen.getByRole("option", { name: optionLabel });
    expect(option.closest(".settings-search-wrap")).not.toBeNull();
    await user.click(option);
    const target = await waitFor(() => { const el = document.getElementById(id); expect(el).not.toBeNull(); return el!; });
    await waitFor(() => { expect(target.closest("[hidden]")).toBeNull(); expect(target).toHaveFocus(); expect(target).toHaveAttribute("data-anchored", "true"); });
    if (withTrackers) expect(screen.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "true");
  });

  it("audits every SETTINGS entry against valid sections, rendered DOM anchors, and Providers copy", async () => {
    const mock = installMockFetch();
    mock.handle("PUT", "/api/preferences", { values: { branch_naming_mode: "custom" } });
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith("/api/shell")) {
        return new Response(JSON.stringify({ attached: true, windows: 1, background: { paused: false, rule: null, profile: "balanced" }, facts: { cli: { installed: true, path: "/usr/local/bin/orbyn", on_path: true, folder: "/usr/local/bin" }, permissions: [{ id: "accessibility", granted: true }, { id: "screen_recording", granted: true }] } }), { status: 200, headers: { "Content-Type": "application/json" } });
      }
      if (url.endsWith("/api/info")) return new Response(JSON.stringify({ ...(await (await baseFetch(input, init)).json()), platform: "macos" }), { status: 200, headers: { "Content-Type": "application/json" } });
      return baseFetch(input, init);
    });
    setIssuesApi(createIssuesMock());
    useUi.getState().setPrefs({ theme: "system" });
    useQuickLauncher.setState({ status: "ready", state: { supported: true, platform: "macos", shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT, shortcut_registered: true, shortcut_message: null } });
    await useWorkspace.getState().refreshAll();
    await useWorkspace.getState().refreshEngines();

    const validSections = new Set<string>(SETTINGS_SECTIONS);
    const bySection = new Map<SettingsSection, string[]>();
    for (const item of SETTINGS) {
      expect(validSections.has(item.section), `${item.id} has valid section`).toBe(true);
      bySection.set(item.section, [...(bySection.get(item.section) ?? []), item.id]);
    }
    for (const [section, ids] of bySection) {
      window.location.hash = `#/settings/${section}`;
      const { unmount } = render(<SettingsPage section={section} onClose={() => undefined} />);
      await waitFor(() => { expect(ids.filter((id) => document.getElementById(id) === null), `Missing DOM anchors in "${section}"`).toEqual([]); }, { timeout: 5000 });
      if (section === "providers") {
        const mcpRow = document.getElementById("providers-mcp-servers")!;
        expect(mcpRow.textContent).not.toMatch(/Config tab/i);
        expect(mcpRow.textContent).toMatch(/Advanced tab/i);
      }
      unmount();
    }
  });
});
