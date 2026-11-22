import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api, request } from "../../api/client";
import { SettingsPage } from "./SettingsPage";
import { scopedFixture } from "./rows/scopedPreferenceFixture.test-support";
import { searchSettings } from "./settingsSearch";
import { DesktopApp } from "./sections/DesktopApp";

vi.mock("../../api/client", async (original) => ({ ...(await original<object>()), request: vi.fn() }));
afterEach(() => vi.restoreAllMocks());
type Info = Awaited<ReturnType<typeof api.info>>;

const platforms = [
  ["windows", true, false],
  ["linux", true, false],
  ["macos", true, true],
  ["macos", false, false],
  ["unknown", true, false],
] as const;

function settingsReplies(platform: string, attached: boolean, info?: Promise<Info>) {
  vi.spyOn(api, "info").mockImplementation(() => info ?? Promise.resolve({ version: "fixture", remote: false, platform, environment_label: "Test computer" }));
  vi.spyOn(api, "shell").mockResolvedValue({ attached, windows: attached ? 1 : 0, facts: { cli: null, permissions: [] } });
  const preferences = scopedFixture([
    { key: "quit_confirmation", value: "hold", default: "direct", source: "global", project_scoped: false },
    { key: "background_activity_profile", value: "balanced", default: "balanced", source: "default", project_scoped: false },
  ]);
  vi.mocked(request).mockImplementation(async (_method, path) => {
    if (path === "/api/settings/preferences/query") return preferences;
    if (path === "/api/settings/project-scopes") return preferences.catalog;
    return [];
  });
}

it.each(platforms)("shows the quit row and search only where supported (%s, desktop %s)", async (platform, attached, supported) => {
  settingsReplies(platform, attached);
  const user = userEvent.setup();
  render(<SettingsPage section="general" onClose={() => undefined} />);
  await screen.findByRole("radio", { name: "Balanced" });
  expect(screen.queryByText(/macOS asks the first time/)).toBeNull();
  if (supported) expect(await screen.findByRole("radiogroup", { name: "Quit confirmation" })).toBeVisible();
  else expect(screen.queryByRole("radiogroup", { name: "Quit confirmation" })).toBeNull();
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Quit confirmation");
  expect(screen.queryByRole("link", { name: "Quit confirmation · General" }) !== null).toBe(supported);
});

it("keeps macOS permission guidance with the permissions it explains", async () => {
  vi.spyOn(api, "shell").mockResolvedValue({ attached: true, windows: 1, facts: { cli: null, permissions: [{ id: "accessibility", granted: true }] } });
  render(<DesktopApp />);
  expect(await screen.findByText(/macOS asks the first time/)).toBeVisible();
  expect(screen.getByText("Granted by macOS")).toBeVisible();
});

it.each(platforms)("filters the platform-specific search entry (%s, desktop %s)", (platform, attached, supported) => {
  expect(searchSettings("Quit confirmation", attached, new Set(), platform).length).toBe(supported ? 1 : 0);
});

it("keeps macOS quit controls hidden until the platform is known", async () => {
  let resolveInfo!: (value: Info) => void;
  settingsReplies("macos", true, new Promise((resolve) => { resolveInfo = resolve; }));
  render(<SettingsPage section="general" onClose={() => undefined} />);
  await screen.findByRole("radio", { name: "Balanced" });
  expect(screen.queryByRole("radiogroup", { name: "Quit confirmation" })).toBeNull();
  resolveInfo({ version: "fixture", remote: false, platform: "macos", environment_label: "Test computer" });
  expect(await screen.findByRole("radiogroup", { name: "Quit confirmation" })).toBeVisible();
});

it("does not expose the quit row or search result when platform discovery fails", async () => {
  settingsReplies("macos", true, Promise.reject(new Error("Unavailable")));
  const user = userEvent.setup();
  render(<SettingsPage section="general" onClose={() => undefined} />);
  await screen.findByRole("radio", { name: "Balanced" });
  expect(screen.queryByRole("radiogroup", { name: "Quit confirmation" })).toBeNull();
  await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "Quit confirmation");
  expect(screen.queryByRole("link", { name: "Quit confirmation · General" })).toBeNull();
});
