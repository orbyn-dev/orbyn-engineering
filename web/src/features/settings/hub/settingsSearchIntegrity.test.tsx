import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { SETTINGS_SECTIONS, useRoute, type SettingsSection } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { setIssuesApi } from "../../issues/api";
import { useQuickLauncher } from "../../launcher/runtime";
import { DEFAULT_QUICK_LAUNCHER_SHORTCUT } from "../../launcher/types";
import { SettingsPage } from "../SettingsPage";
import { rowKeyForSettingId } from "../settingsLink";
import { SETTINGS, searchSettings } from "../settingsSearch";

function RoutedSettings() {
  const route = useRoute();
  return <SettingsPage section={route.name === "settings" ? route.section : null} row={route.name === "settings" ? route.row : undefined} onClose={() => undefined} />;
}

async function openSettings(hash: string) {
  await useWorkspace.getState().refreshAll();
  await useWorkspace.getState().refreshEngines();
  window.location.hash = hash;
  return render(<RoutedSettings />);
}

async function pickSearch(user: ReturnType<typeof userEvent.setup>, query: string, optionLabel: string) {
  await user.type(screen.getByRole("combobox", { name: "Search settings" }), query);
  const option = screen.getByRole("option", { name: optionLabel });
  expect(option.closest(".settings-search-wrap")).not.toBeNull();
  await user.click(option);
}

async function expectAnchored(id: string) {
  const target = await waitFor(() => { const el = document.getElementById(id); expect(el).not.toBeNull(); return el!; });
  await waitFor(() => { expect(target.closest("[hidden]")).toBeNull(); expect(target).toHaveFocus(); expect(target).toHaveAttribute("data-anchored", "true"); });
  return target;
}

afterEach(() => { setIssuesApi(null); useUi.getState().setPrefs({ theme: "dark" }); useQuickLauncher.setState({ status: "idle", state: null, errorMessage: null }); window.location.hash = ""; vi.restoreAllMocks(); });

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
    expect(searchSettings("pr templates", false)[0]?.id).toBe("source-control-pr-templates");
  });

  it("renders a retryable error (not 'not enabled') when /api/issues/trackers fails with 500", async () => {
    const user = userEvent.setup();
    installMockFetch();
    let fail = true;
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation((input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith("/api/issues/trackers")) {
        return Promise.resolve(new Response(JSON.stringify(fail ? { code: "internal", message: "Tracker backend down." } : [{ tracker: "github", connected: true }]), { status: fail ? 500 : 200, headers: { "Content-Type": "application/json" } }));
      }
      return baseFetch(input, init);
    });
    await openSettings("#/settings/providers");
    await pickSearch(user, "Issue trackers", "Issue trackers · Providers & Models");
    const target = await expectAnchored("source-control-issue-trackers");
    expect(target).toHaveTextContent("Couldn’t load issue trackers");
    expect(target).not.toHaveTextContent(/not enabled/i);
    fail = false;
    await user.click(screen.getByRole("button", { name: /try again|retry/i }));
    await waitFor(() => expect(screen.getByRole("table", { name: "Issue trackers" })).toBeVisible());
  });

  it("falls back to the controlling parent row when a conditional child setting is hidden", async () => {
    const user = userEvent.setup();
    installMockFetch();
    useUi.getState().setPrefs({ theme: "dark" });
    await openSettings("#/settings/general");
    await pickSearch(user, "Light theme", "Light theme · General");
    await expectAnchored("appearance-theme");
    await pickSearch(user, "Branch name instructions", "Branch name instructions · Providers & Models");
    await expectAnchored("source-control-branch-naming");
  });

  it.each([
    ["Actions", "Actions · Projects", "projects-actions", false],
    ["Chief wake ceiling", "Chief wake ceiling · Crew & Bots", "crew-chief-wake-ceiling", false],
    ["Issue trackers", "Issue trackers · Providers & Models", "source-control-issue-trackers", false],
    ["Issue trackers", "Issue trackers · Providers & Models", "source-control-issue-trackers", true],
    ["Screen Recording", "Screen Recording · Permissions & Safety", "general-screen-recording", false],
  ])("navigates from search for %s (trackers=%s) to a visible, uncollapsed, focused anchor", async (query, optionLabel, id, withTrackers) => {
    const user = userEvent.setup();
    installMockFetch();
    if (withTrackers) setIssuesApi(createIssuesMock());
    await openSettings(withTrackers ? "#/settings/providers" : "#/settings/general");
    await pickSearch(user, query, optionLabel);
    await expectAnchored(id);
    if (withTrackers) expect(screen.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "true");
  });

  it("gives Default model and Orbyn Harness status distinct row addresses, anchors each independently, and preserves legacy links (UX-228)", async () => {
    const seenAddresses = new Map<string, string>();
    for (const item of SETTINGS) {
      const rowKey = rowKeyForSettingId(item.id);
      if (!rowKey) continue;
      const address = `${item.section}/${rowKey}`;
      expect(seenAddresses.has(address), `Duplicate settings address "${address}" for ${item.id} and ${seenAddresses.get(address)}`).toBe(false);
      seenAddresses.set(address, item.id);
    }

    const user = userEvent.setup();
    installMockFetch();
    const { unmount } = await openSettings("#/settings/general");
    await pickSearch(user, "Default model", "Default model · Providers & Models");
    await expectAnchored("projects-default-model");
    expect(window.location.hash).toBe("#/settings/providers/default-model");

    await pickSearch(user, "Orbyn Harness status", "Orbyn Harness status · Providers & Models");
    await expectAnchored("harness-status");
    expect(window.location.hash).toBe("#/settings/providers/status");
    unmount();

    await openSettings("#/settings/providers/harness-default-model");
    await expectAnchored("harness-status");
    expect(screen.queryByText(/This setting is unavailable/i)).toBeNull();
  });

  it("audits every SETTINGS entry against valid sections, rendered DOM anchors, and Providers copy", async () => {
    const mock = installMockFetch();
    mock.handle("PUT", "/api/preferences", { values: { branch_naming_mode: "custom" } });
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith("/api/shell")) return new Response(JSON.stringify({ attached: true, windows: 1, background: { paused: false, rule: null, profile: "balanced" }, facts: { cli: { installed: true, path: "/usr/local/bin/orbyn", on_path: true, folder: "/usr/local/bin" }, permissions: [{ id: "accessibility", granted: true }] } }), { status: 200, headers: { "Content-Type": "application/json" } });
      if (url.endsWith("/api/info")) return new Response(JSON.stringify({ ...(await (await baseFetch(input, init)).json()), platform: "macos" }), { status: 200, headers: { "Content-Type": "application/json" } });
      return baseFetch(input, init);
    });
    setIssuesApi(createIssuesMock());
    useUi.getState().setPrefs({ theme: "system" });
    useQuickLauncher.setState({ status: "ready", state: { supported: true, platform: "macos", shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT, shortcut_registered: true, shortcut_message: null } });
    await useWorkspace.getState().refreshAll();
    await useWorkspace.getState().refreshEngines();
    const valid = new Set<string>(SETTINGS_SECTIONS);
    const bySection = new Map<SettingsSection, string[]>();
    for (const item of SETTINGS) { expect(valid.has(item.section)).toBe(true); bySection.set(item.section, [...(bySection.get(item.section) ?? []), item.id]); }
    for (const [section, ids] of bySection) {
      window.location.hash = `#/settings/${section}`;
      const { unmount } = render(<SettingsPage section={section} onClose={() => undefined} />);
      await waitFor(() => { expect(ids.filter((id) => document.getElementById(id) === null), `Missing in "${section}"`).toEqual([]); }, { timeout: 5000 });
      if (section === "providers") {
        expect(document.getElementById("providers-mcp-servers")).toBeNull();
        expect(document.getElementById("providers-connect-apps")).toBeNull();
      }
      unmount();
    }
  });
});
