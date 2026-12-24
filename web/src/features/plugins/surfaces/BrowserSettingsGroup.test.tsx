import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { preferenceWrites, sentEdits } from "../../settings/rows/preferenceWrites.test-support";
import { BrowserPluginPage } from "./BuiltinPluginPages";
import { BrowserSettingsGroup } from "./BrowserSettingsGroup";

describe("Unified Browser settings in #/plugins/browser", () => {
  let mock: MockApi;
  beforeEach(() => {
    mock = installMockFetch();
    useUi.setState(useUi.getInitialState(), true);
    useUi.getState().setPrefs({ linkTarget: "system", autoFloatPreview: false });
  });
  afterEach(() => vi.restoreAllMocks());

  it("renders all unified Browser settings in BrowserPluginPage and saves edits", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
    const user = userEvent.setup();
    render(<BrowserPluginPage />);
    expect(await screen.findByRole("heading", { name: "Browser settings" })).toBeVisible();
    await user.click(within(await screen.findByRole("radiogroup", { name: "Preview appearance" })).getByRole("radio", { name: "Dark" }));
    await waitFor(() => expect(sentEdits()).toContainEqual({ preview_appearance: { op: "set", value: "dark" } }));

    const zoom = screen.getByRole("spinbutton", { name: "Preview zoom" });
    await user.clear(zoom);
    await user.type(zoom, "1.5");
    await user.tab();
    await waitFor(() => expect(sentEdits()).toContainEqual({ preview_zoom: { op: "set", value: 1.5 } }));

    await user.click(within(screen.getByRole("radiogroup", { name: "Open links in" })).getByRole("radio", { name: "Browser panel" }));
    expect(useUi.getState().linkTarget).toBe("in-app");
    await user.click(screen.getByRole("switch", { name: "Open links from other apps here" }));
    await waitFor(() => expect(preferenceWrites().some((write) => "open_web_links_in_app" in write.edits)).toBe(true));
    await user.click(screen.getByRole("switch", { name: "Float pages agents open" }));
    expect(useUi.getState().autoFloatPreview).toBe(true);
    await user.click(screen.getByRole("switch", { name: "Let agents use the browser" }));
    await waitFor(() => expect(preferenceWrites().some((write) => "enable_agent_browser_access" in write.edits)).toBe(true));
    expect(screen.getByRole("heading", { name: "Browser profiles" })).toBeVisible();
  });

  it("omits Open links from other apps here on a Windows client", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    render(<BrowserSettingsGroup />);
    expect(await screen.findByRole("switch", { name: "Let agents use the browser" })).toBeVisible();
    expect(screen.queryByRole("switch", { name: "Open links from other apps here" })).toBeNull();
  });

  it("shows local UI browser settings immediately even when server preferences fail to load", async () => {
    mock.fail("/api/settings/preferences/query", 1, 500, "internal", "Preferences service unavailable.", "POST");
    render(<BrowserSettingsGroup />);
    expect(screen.getByRole("button", { name: "Search engine" })).toBeVisible();
    expect(screen.getByRole("radiogroup", { name: "Open links in" })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Float pages agents open" })).toBeVisible();
    expect(await screen.findByText("Couldn’t load browser preferences")).toBeVisible();
  });

  it("shows project override provenance for Let agents use the browser and resets project overrides", async () => {
    mock.handle("PUT", "/api/projects/p-app/preferences", { values: { enable_agent_browser_access: false } });
    const user = userEvent.setup();
    render(<BrowserSettingsGroup />);
    expect(await screen.findByText(/Overridden in 1 project/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Reset project overrides" }));
    await waitFor(() => expect(sentEdits()).toContainEqual({ enable_agent_browser_access: { op: "reset_overrides", project_ids: ["p-app"] } }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Reset project overrides" })).toBeNull());
  });

  it("offers Retry and Revert when saving Preview zoom fails", async () => {
    const user = userEvent.setup();
    render(<BrowserSettingsGroup />);
    const zoom = await screen.findByRole("spinbutton", { name: "Preview zoom" });
    mock.fail("/api/settings/preferences", 1, 500, "internal", "Could not save zoom.", "PUT");
    await user.clear(zoom);
    await user.type(zoom, "2");
    await user.tab();
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Could not save zoom.")).toBeVisible();
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(sentEdits()).toContainEqual({ preview_zoom: { op: "set", value: 2 } }));
    expect(screen.queryByText("Could not save zoom.")).toBeNull();
  });

  it("defines .setting-toggle-bare in base.css and responsive plugin chrome styles outside Settings", () => {
    const baseCss = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");
    const pluginsCss = readFileSync(join(process.cwd(), "src/features/plugins/ui/plugins.css"), "utf8");
    const surfacesCss = readFileSync(join(process.cwd(), "src/features/plugins/ui/plugins-surfaces.css"), "utf8");

    expect(baseCss).toMatch(/\.setting-toggle-bare\s*\{[^}]*gap:\s*0;/s);
    expect(baseCss).toMatch(/\.setting-toggle-bare\s+\.native-toggle-copy\s*\{[^}]*clip-path:\s*inset\(50%\);/s);
    expect(pluginsCss).toMatch(/\.plugins-search-wrap\s+\.native-search-pill\s*\{[^}]*width:\s*100%;/s);
    expect(pluginsCss).toMatch(/\.plugins-detail-head\s*>\s*\.plugins-crumb-bar\s*\{[^}]*padding-right:/s);
    expect(pluginsCss).toMatch(/\.plugins-detail-title-left\s+h1\s*\{[^}]*font-size:\s*var\(--text-page\);/s);
    expect(surfacesCss).toMatch(/\.plugins-devices-table\s+\.set-tr\.h\s*\{\s*display:\s*none;\s*\}/s);
  });
});
