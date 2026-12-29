import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createSnapshotMock } from "../../../../mock/snapshot";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { SnapshotRuntime, SnapshotSettingsSection } from "../../snapshot";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../../snapshot/runtime";
import { installSnapshotTransport } from "../../snapshot/shell";
import * as pluginsApi from "../api";
import { api } from "../api";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";
import { DevicesPluginPage } from "./BuiltinPluginPages";

describe("DevicesPluginPage", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("UX-149: keeps column headers accessible and labels stacked cells on narrow widths", async () => {
    vi.spyOn(pluginsApi, "deviceTools").mockResolvedValue({
      checked_at: "2026-12-27T00:00:00Z",
      tools: [
        { id: "xcrun", name: "Xcode simctl", required: true, state: "ready", version: "16.2", note: "Installed" },
        { id: "adb", name: "Android adb", required: false, state: "missing", note: "Not installed" },
      ],
    });
    render(<DevicesPluginPage />);
    const table = await screen.findByRole("table", { name: "Device tools" });
    expect(within(table).getAllByRole("columnheader").map((el) => el.textContent)).toEqual([
      "Tool",
      "Role",
      "Status",
      "Details",
    ]);
    const dataRows = within(table).getAllByRole("row").slice(1);
    expect(dataRows).toHaveLength(2);
    for (const row of dataRows) {
      expect(within(row).getAllByRole("cell").map((el) => el.getAttribute("data-label"))).toEqual([
        "Tool",
        "Role",
        "Status",
        "Details",
      ]);
    }

    const surfacesCss = readFileSync(join(process.cwd(), "src/features/plugins/ui/plugins-surfaces.css"), "utf8");
    expect(surfacesCss).not.toMatch(/\.plugins-devices-table\s+\.set-tr\.h\s*\{[^}]*display:\s*none/s);
    expect(surfacesCss.match(/\.plugins-devices-table\s+\.set-tr\.h\s*\{[^}]*clip-path:\s*inset\(50%\)/gs)).toHaveLength(2);
    expect(surfacesCss).toMatch(/\.plugins-devices-table\s+\.set-tr\s*>\s*:is\(:nth-child\(1\),\s*:nth-child\(3\)\)\[data-label\]::before/);
    expect(surfacesCss).toMatch(/\.plugins-devices-table\s+\.set-tr\s*>\s*:is\(:nth-child\(2\),\s*:nth-child\(4\)\)\[data-label\]::before/);
  });
});

describe("SnapShotPluginPage", () => {
  afterEach(() => {
    cleanup();
    resetPluginsStore();
    resetSnapshotRuntimeForTests();
    installSnapshotTransport(null);
    useUi.setState(useUi.getInitialState(), true);
    vi.restoreAllMocks();
  });

  it("UX-517: renders a single Enable Point and Chat switch, preserves setup/off copy and recorder reset, avoids stray setup on failure, and keeps standalone SnapshotSettingsSection intact", async () => {
    const mock = installMockFetch();
    installSnapshotTransport(createSnapshotMock({ manual: true }));
    const user = userEvent.setup();
    const page = render(<><SnapshotRuntime /><PluginsPage plugin="snap_shot" /></>);

    expect(await screen.findByRole("heading", { level: 1, name: "Point and Chat" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    await waitFor(() => expect(useSnapshot.getState().status).toBe("ready"));

    const enableSwitch = screen.getByRole("switch", { name: "Enable Point and Chat" });
    expect(enableSwitch).toBeChecked();
    expect(screen.queryByRole("switch", { name: "Point and Chat" })).toBeNull();
    expect(screen.queryByRole("heading", { level: 2, name: "Point and Chat" })).toBeNull();
    expect(screen.getByText("Shortcut")).toBeVisible();

    // Open ShortcutRecorder and setup dialog, then turn OFF: both close cleanly and privacy note shows.
    await user.click(screen.getByRole("button", { name: "Change" }));
    expect(screen.getByRole("group", { name: "Shortcut recorder" })).toBeVisible();
    act(() => useSnapshot.getState().openSetup("all"));
    expect(await screen.findByRole("dialog", { name: "Set up Point and Chat" })).toBeVisible();
    await user.click(enableSwitch);
    await waitFor(() => expect(enableSwitch).not.toBeChecked());
    expect(screen.queryByRole("dialog", { name: "Set up Point and Chat" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Shortcut recorder" })).toBeNull();
    expect(screen.queryByText("Shortcut")).toBeNull();
    expect(screen.getByText("Off. Orbyn registers no shortcut and asks macOS for nothing until you turn this on.")).toBeVisible();

    // Failing to toggle ON must not open setup.
    mock.fail("/api/plugins/snap_shot", 1, 500, "toggle_failed", "Could not save Point and Chat.", "PUT");
    await user.click(enableSwitch);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save Point and Chat.");
    expect(enableSwitch).not.toBeChecked();
    expect(screen.queryByRole("dialog", { name: "Set up Point and Chat" })).toBeNull();

    // Succeeding on toggle ON opens setup and does not revive the closed ShortcutRecorder.
    await user.click(enableSwitch);
    await waitFor(() => expect(enableSwitch).toBeChecked());
    expect(await screen.findByRole("dialog", { name: "Set up Point and Chat" })).toBeVisible();
    expect(screen.queryByRole("group", { name: "Shortcut recorder" })).toBeNull();
    page.unmount();

    // Standalone SnapshotSettingsSection keeps its own heading and toggle switch.
    render(<SnapshotSettingsSection />);
    expect(screen.getByRole("heading", { level: 2, name: "Point and Chat" })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Point and Chat" })).toBeVisible();
  });

  it("UX-517: ignores late toggle-on resolution after unmount or superseded toggle-off, and aligns fallback with snapshotEnabled", async () => {
    const mock = installMockFetch();
    installSnapshotTransport(createSnapshotMock({ manual: true }));
    const user = userEvent.setup();

    // When overview fails to load, header fallback matches useUi.snapshotEnabled (false -> unchecked).
    useUi.getState().setPrefs({ snapshotEnabled: false });
    mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Overview unavailable.");
    const errPage = render(<><SnapshotRuntime /><PluginsPage plugin="snap_shot" /></>);
    expect(await screen.findByRole("alert")).toHaveTextContent("Overview unavailable.");
    await waitFor(() => expect(useSnapshot.getState().status).toBe("ready"));
    expect(screen.getByRole("switch", { name: "Enable Point and Chat" })).not.toBeChecked();
    errPage.unmount();
    resetPluginsStore();

    // Unmounting while togglePlugin(ON) is in-flight must not call openSetup when it resolves.
    let resolveToggle!: (v: never) => void;
    const toggleApiSpy = vi.spyOn(api, "togglePlugin").mockImplementationOnce(() => new Promise((r) => { resolveToggle = r; }));
    const page1 = render(<><SnapshotRuntime /><PluginsPage plugin="snap_shot" /></>);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    await waitFor(() => expect(useSnapshot.getState().status).toBe("ready"));
    const openSetupSpy = vi.spyOn(useSnapshot.getState(), "openSetup");
    await user.click(screen.getByRole("switch", { name: "Enable Point and Chat" }));
    page1.unmount();
    resolveToggle({ id: "snap_shot", name: "Point and Chat", description: "", enabled: true } as never);
    await Promise.resolve();
    await Promise.resolve();
    expect(openSetupSpy).not.toHaveBeenCalled();
    toggleApiSpy.mockRestore();

    // Superseded ON -> OFF must not call openSetup when the earlier ON resolves late.
    let resolveFirst!: (v: never) => void;
    let calls = 0;
    usePluginsStore.setState({
      togglePlugin: vi.fn((_id, next) => {
        calls += 1;
        if (calls === 1) return new Promise((r) => { resolveFirst = r; });
        return Promise.resolve({ id: "snap_shot", name: "Point and Chat", description: "", enabled: next } as never);
      }) as ReturnType<typeof usePluginsStore.getState>["togglePlugin"],
    });
    const ov = usePluginsStore.getState().overview!;
    usePluginsStore.setState({ overview: { ...ov, plugins: ov.plugins.map((p) => (p.id === "snap_shot" ? { ...p, enabled: false } : p)) } });
    render(<><SnapshotRuntime /><PluginsPage plugin="snap_shot" /></>);
    const sw = await screen.findByRole("switch", { name: "Enable Point and Chat" });
    await user.click(sw); // ON (in-flight, savingIds untouched by mock -> clickable again)
    await user.click(sw); // OFF supersedes ON
    resolveFirst({ id: "snap_shot", name: "Point and Chat", description: "", enabled: true } as never);
    await Promise.resolve();
    await Promise.resolve();
    expect(openSetupSpy).not.toHaveBeenCalled();
  });
});
