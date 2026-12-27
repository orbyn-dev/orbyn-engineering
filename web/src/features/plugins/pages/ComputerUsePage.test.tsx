import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, withTauriBridge as clearTauriBridge } from "../../../test-support";
import { api } from "../api";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";
import { ComputerUsePage } from "./ComputerUsePage";
import { formatAppDisplayName } from "./computerUseAppFormat";

describe("ComputerUsePage permissions lifecycle", () => {
  beforeEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    installMockFetch();
  });

  afterEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    vi.restoreAllMocks();
  });

  it("shows Screen Recording relaunch hint when ungranted, refreshes on focus, auto-polls on open, and subscribes to live updates", async () => {
    const callbacks = new Map<number, (event: unknown) => void>();
    let nextCb = 1;
    let screenRecordingGranted = false;

    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
      if (command === "computer_permissions_status") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: screenRecordingGranted,
          microphone: true,
          all_granted: false,
          polling: false,
          panes: [],
          screen_recording_requires_relaunch: !screenRecordingGranted,
          ad_hoc_signed: false,
        };
      }
      if (command === "computer_permissions_open_pane") {
        return { ok: true, args };
      }
      if (command === "computer_permissions_start_poll") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: screenRecordingGranted,
          microphone: true,
          all_granted: false,
          polling: true,
          panes: [],
          screen_recording_requires_relaunch: !screenRecordingGranted,
          ad_hoc_signed: false,
        };
      }
      if (command === "computer_permissions_stop_poll") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: screenRecordingGranted,
          microphone: true,
          all_granted: false,
          polling: false,
          panes: [],
        };
      }
      if (command === "plugin:event|listen") {
        return 71;
      }
      return null;
    });

    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb: (event: unknown) => void) => {
        const id = nextCb++;
        callbacks.set(id, cb);
        return id;
      },
    };

    const user = userEvent.setup();
    const { unmount } = render(<ComputerUsePage />);

    // Screen Recording shows relaunch hint when not granted on macOS.
    expect(
      await screen.findByText("After turning it on in System Settings, quit and reopen Orbyn Engineering."),
    ).toBeVisible();

    // Window focus re-reads permissions and clears the relaunch hint once granted.
    screenRecordingGranted = true;
    window.dispatchEvent(new Event("focus"));
    await waitFor(() =>
      expect(
        screen.queryByText("After turning it on in System Settings, quit and reopen Orbyn Engineering."),
      ).toBeNull(),
    );

    // Clicking Open System Settings opens the pane and starts polling for that pane.
    await user.click(screen.getByRole("button", { name: "Open System Settings for Accessibility" }));
    expect(invoke).toHaveBeenCalledWith("computer_permissions_open_pane", {
      pane: "accessibility",
    });
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("computer_permissions_start_poll", {
        panes: ["accessibility"],
      }),
    );

    // Polling takes over the single permissions subscription so listeners are not duplicated.
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", {
        event: "computer:permissions_updated",
        eventId: 71,
      }),
    );

    // Window focus while polling is true STILL triggers an immediate fresh computer_permissions_status fetch.
    const statusCallsBeforeFocus = invoke.mock.calls.filter(
      ([command]) => command === "computer_permissions_status",
    ).length;
    window.dispatchEvent(new Event("focus"));
    await waitFor(() =>
      expect(
        invoke.mock.calls.filter(([command]) => command === "computer_permissions_status").length,
      ).toBeGreaterThan(statusCallsBeforeFocus),
    );

    // Check permissions button calls startPermissionPoll (which returns fresh status without racing).
    const startPollBeforeClick = invoke.mock.calls.filter(
      ([command]) => command === "computer_permissions_start_poll",
    ).length;
    await user.click(screen.getByRole("button", { name: "Check permissions" }));
    await waitFor(() =>
      expect(
        invoke.mock.calls.filter(([command]) => command === "computer_permissions_start_poll").length,
      ).toBeGreaterThan(startPollBeforeClick),
    );

    // Live desktop shell event updates store permissions while mounted.
    const activeListener = callbacks.get(nextCb - 1);
    expect(activeListener).toBeDefined();
    activeListener!({
      payload: {
        platform: "macos",
        accessibility: true,
        screen_recording: true,
        microphone: true,
        all_granted: true,
        polling: false,
        panes: [],
      },
    });
    await waitFor(() => expect(usePluginsStore.getState().permissions?.accessibility).toBe(true));

    // Unmount cleans up focus listener, event subscription, and stops polling.
    const statusCallsBeforeUnmount = invoke.mock.calls.filter(
      ([command]) => command === "computer_permissions_status",
    ).length;
    unmount();
    window.dispatchEvent(new Event("focus"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("computer_permissions_stop_poll"));
    const statusCallsAfterUnmount = invoke.mock.calls.filter(
      ([command]) => command === "computer_permissions_status",
    ).length;
    expect(statusCallsAfterUnmount).toBe(statusCallsBeforeUnmount);
  });

  it("hides Screen Recording relaunch hint on non-macOS platforms", async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status" || command === "computer_permissions_stop_poll") {
        return {
          platform: "windows",
          accessibility: true,
          screen_recording: false,
          microphone: true,
          all_granted: false,
          polling: false,
          panes: [],
        };
      }
      if (command === "plugin:event|listen") return 72;
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
    };

    render(<ComputerUsePage />);
    await waitFor(() => expect(usePluginsStore.getState().permissions?.platform).toBe("windows"));
    expect(
      screen.queryByText("After turning it on in System Settings, quit and reopen Orbyn Engineering."),
    ).toBeNull();
  });

  it("shows Checking… pills without flashing Requires desktop app while desktop permissions are loading", async () => {
    let resolveStatus!: (value: unknown) => void;
    const statusPending = new Promise((resolve) => { resolveStatus = resolve; });
    const invoke = vi.fn((command: string) =>
      command === "computer_permissions_status" ? statusPending : command === "plugin:event|listen" ? Promise.resolve(73) : Promise.resolve(null),
    );
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke, transformCallback: () => 1 };
    vi.spyOn(api, "computerPermissions").mockRejectedValue(new Error("fallback to desktop bridge"));

    render(<ComputerUsePage />);
    const permSection = screen.getByRole("region", { name: "System permissions" });
    expect(within(permSection).queryByText(/Requires desktop app/i)).toBeNull();
    expect(within(permSection).getAllByText("Checking…")).toHaveLength(3);
    expect(within(permSection).getByRole("button", { name: "Open System Settings for Accessibility" })).toBeDisabled();

    resolveStatus({ platform: "macos", accessibility: true, screen_recording: false, microphone: true, all_granted: false, polling: false, panes: [] });
    await waitFor(() => expect(within(permSection).queryByText("Checking…")).toBeNull());
    expect(within(permSection).queryByText(/Requires desktop app/i)).toBeNull();
    expect(within(permSection).getAllByText("Granted")).toHaveLength(2);
    expect(within(permSection).getByText("Not granted")).toBeVisible();
    expect(within(permSection).getByRole("button", { name: "Open System Settings for Accessibility" })).toBeEnabled();
  });
});

describe("ComputerUsePage running-app picker", () => {
  beforeEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    installMockFetch();
  });

  afterEach(() => {
    clearTauriBridge();
    vi.restoreAllMocks();
    resetPluginsStore();
  });

  it("lists running apps in the picker and grants one in a single click", async () => {
    const safariIcon = "data:image/png;base64,iVBORw0KGgo=";
    vi.spyOn(api, "listComputerApps").mockResolvedValue([
      {
        id: "com.apple.Safari",
        name: "Safari",
        pid: 412,
        bundle_id: "com.apple.Safari",
        is_active: true,
        icon_data_url: safariIcon,
      },
    ]);
    const upsertSpy = vi.spyOn(api, "upsertComputerGrant").mockResolvedValue({
      app_id: "com.apple.Safari",
      bundle_or_aumid: "com.apple.Safari",
      display_name: "Safari",
      icon_data_url: safariIcon,
      decision: "always_allow",
      updated_at: "2026-12-22T07:00:00Z",
    });

    const user = userEvent.setup();
    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    const allowBtn = await screen.findByRole("button", { name: "Allow Safari" });
    await user.click(allowBtn);

    expect(upsertSpy).toHaveBeenCalledExactlyOnceWith({
      app_id: "com.apple.Safari",
      bundle_or_aumid: "com.apple.Safari",
      display_name: "Safari",
      icon_data_url: safariIcon,
      decision: "always_allow",
    });
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "Allow Safari" })).toBeNull(),
    );
    expect(screen.getByText("No ungranted running apps found.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Refresh apps" })).toBeVisible();
  });

  it("links Safety & interrupts to Permissions & Safety without duplicate toggles, shows ad-hoc signing banner, formats bundle IDs cleanly, preserves icons on decision change, and exposes Open floating pill on desktop", async () => {
    const finderIcon = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status" || command === "computer_permissions_stop_poll") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: false,
          microphone: true,
          all_granted: false,
          polling: false,
          panes: [],
          screen_recording_requires_relaunch: true,
          ad_hoc_signed: true,
        };
      }
      if (command === "plugin:event|listen") return 88;
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
    };

    vi.spyOn(api, "listComputerGrants").mockResolvedValue([
      {
        app_id: "com.apple.finder",
        bundle_or_aumid: "com.apple.finder",
        display_name: "com.apple.finder",
        decision: "always_allow",
        updated_at: "2026-12-22T07:00:00Z",
      },
      {
        app_id: "com.kinqsradio.orbyn.engineering",
        bundle_or_aumid: "com.kinqsradio.orbyn.engineering",
        display_name: "com.kinqsradio.orbyn.engineering",
        decision: "allow_once",
        updated_at: "2026-12-22T07:01:00Z",
      },
    ]);
    vi.spyOn(api, "listComputerApps").mockResolvedValue([
      {
        id: "com.apple.finder",
        name: "Finder",
        pid: 101,
        bundle_id: "com.apple.finder",
        is_active: false,
        icon_data_url: finderIcon,
      },
    ]);
    const upsertSpy = vi.spyOn(api, "upsertComputerGrant").mockImplementation(async (req) => ({
      app_id: req.app_id,
      bundle_or_aumid: req.bundle_or_aumid,
      display_name: req.display_name,
      icon_data_url: req.icon_data_url,
      decision: req.decision,
      updated_at: "2026-12-22T07:05:00Z",
    }));

    expect(formatAppDisplayName("com.apple.finder", "com.apple.finder")).toBe("Finder");
    expect(formatAppDisplayName("com.google.Chrome", "com.google.Chrome")).toBe("Chrome");
    expect(formatAppDisplayName("com.kinqsradio.orbyn.engineering", "")).toBe("Orbyn Engineering");
    expect(formatAppDisplayName("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "")).toBe(
      "WindowsTerminal",
    );

    const user = userEvent.setup();
    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    // 1. Ad-hoc signing warning banner displays when ad_hoc_signed && missing permissions.
    const adHocBanner = await screen.findByTestId("ad-hoc-signing-banner");
    expect(adHocBanner).toHaveTextContent(/ad-hoc signed/i);
    expect(adHocBanner).toHaveTextContent(/make-dev-signing-cert\.sh/i);

    // 2. Open floating pill button is rendered on desktop and invokes live_pill_show.
    await user.click(screen.getByRole("button", { name: "Open floating pill" }));
    expect(invoke).toHaveBeenCalledWith("live_pill_show", { options: { mode: "ready" } });

    // 3. Safety & interrupts exposes editable switches directly on Computer Use and syncs computer_safety_configure on desktop.
    const safetySection = screen.getByRole("region", { name: "Safety and interrupts" });
    expect(within(safetySection).queryByText(/Unavailable/i)).toBeNull();
    const pointerSwitch = within(safetySection).getByRole("switch", { name: "Auto-pause on pointer movement" });
    const escSwitch = within(safetySection).getByRole("switch", { name: "Double-Esc panic abort" });
    expect(pointerSwitch).toBeChecked();
    expect(escSwitch).toBeChecked();
    expect(within(safetySection).queryByRole("link", { name: /Permissions & Safety/i })).toBeNull();

    await user.click(pointerSwitch);
    await waitFor(() => expect(usePluginsStore.getState().overview?.computer_use.pointer_pause).toBe(false));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("computer_safety_configure", { pointerPause: false, doubleEscAbort: true }));

    await user.click(escSwitch);
    await waitFor(() => expect(usePluginsStore.getState().overview?.computer_use.double_esc_abort).toBe(false));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("computer_safety_configure", { pointerPause: false, doubleEscAbort: false }));

    // 4. Per-app consent rows show friendly names ("Finder", "Orbyn Engineering"), monogram "O", and icon from runningApps.
    const consentSection = screen.getByRole("region", { name: "Per-app consent" });
    expect(await within(consentSection).findByText("Finder")).toBeVisible();
    expect(within(consentSection).getByText("Orbyn Engineering")).toBeVisible();
    expect(within(consentSection).getByText("O")).toBeVisible();
    const finderImg = consentSection.querySelector(`img[src="${finderIcon}"]`);
    expect(finderImg).not.toBeNull();

    // 5. Changing grant decision preserves both enriched display_name and icon_data_url.
    await user.click(within(consentSection).getByRole("button", { name: "Decision for Finder" }));
    await user.click(screen.getByRole("option", { name: "Deny" }));
    await waitFor(() =>
      expect(upsertSpy).toHaveBeenCalledWith({
        app_id: "com.apple.finder",
        bundle_or_aumid: "com.apple.finder",
        display_name: "Finder",
        icon_data_url: finderIcon,
        decision: "deny",
      }),
    );
  });

  it("hides ad-hoc warning when required panes are granted or build is signed, and preserves stored grant icon when runningApps is empty", async () => {
    const storedIcon =
      "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let statusPayload = {
      platform: "macos",
      accessibility: true,
      screen_recording: true,
      microphone: false,
      all_granted: false,
      polling: false,
      panes: [],
      ad_hoc_signed: true,
    };
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status" || command === "computer_permissions_stop_poll") {
        return statusPayload;
      }
      if (command === "plugin:event|listen") return 91;
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
    };

    vi.spyOn(api, "listComputerApps").mockResolvedValue([]);
    vi.spyOn(api, "listComputerGrants").mockResolvedValue([
      {
        app_id: "com.apple.Safari",
        bundle_or_aumid: "com.apple.Safari",
        display_name: "Safari",
        icon_data_url: storedIcon,
        decision: "always_allow",
        updated_at: "2026-12-22T08:00:00Z",
      },
    ]);
    const upsertSpy = vi.spyOn(api, "upsertComputerGrant").mockImplementation(async (req) => ({
      app_id: req.app_id,
      bundle_or_aumid: req.bundle_or_aumid,
      display_name: req.display_name,
      icon_data_url: req.icon_data_url,
      decision: req.decision,
      updated_at: "2026-12-22T08:01:00Z",
    }));

    const user = userEvent.setup();
    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().permissions?.accessibility).toBe(true));

    // Optional microphone ungranted + ad_hoc_signed=true must NOT show the ad-hoc Computer Use warning.
    expect(screen.queryByTestId("ad-hoc-signing-banner")).toBeNull();

    // Non-ad-hoc signed build with missing required panes must also NOT show the ad-hoc warning.
    statusPayload = { ...statusPayload, accessibility: false, ad_hoc_signed: false };
    window.dispatchEvent(new Event("focus"));
    await waitFor(() => expect(usePluginsStore.getState().permissions?.accessibility).toBe(false));
    expect(screen.queryByTestId("ad-hoc-signing-banner")).toBeNull();

    // Changing decision preserves stored grant.icon_data_url even when runningApps is empty.
    const consentSection = screen.getByRole("region", { name: "Per-app consent" });
    await user.click(within(consentSection).getByRole("button", { name: "Decision for Safari" }));
    await user.click(screen.getByRole("option", { name: "Deny" }));
    await waitFor(() =>
      expect(upsertSpy).toHaveBeenCalledWith({
        app_id: "com.apple.Safari",
        bundle_or_aumid: "com.apple.Safari",
        display_name: "Safari",
        icon_data_url: storedIcon,
        decision: "deny",
      }),
    );
  });

  it("renders Orbyn Computer Use.app helper row, helper copy, routes pane open and Restart helper to daemon, and skips Tauri safety configure", async () => {
    const helperPath = "/Users/dev/Library/Application Support/Orbyn/Orbyn Computer Use.app";
    let helperRunning = true;
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status") {
        // Stale shell status claiming everything is granted — must be ignored!
        return {
          platform: "macos",
          accessibility: true,
          screen_recording: true,
          microphone: true,
          all_granted: true,
          polling: false,
          panes: [],
        };
      }
      if (command === "plugin:event|listen") return 95;
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
    };

    const permissionsSpy = vi.spyOn(api, "computerPermissions").mockImplementation(async () => ({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: true,
      helper_installed: true,
      helper_running: helperRunning,
      helper_bundle_id: "com.orbyn.computer-use",
      helper_bundle_path: helperPath,
      ad_hoc_signed: true,
      screen_recording_requires_relaunch: true,
    }));
    const openPaneSpy = vi
      .spyOn(api, "openComputerPermissionPane")
      .mockResolvedValue({ opened: true, ok: true, pane: "accessibility" });
    const restartQueue: Array<{ resolve: (v: { installed: boolean; running: boolean; pid: number; bundle_id: string; bundle_path: string; ad_hoc_signed: boolean }) => void; reject: (e: Error) => void }> = [];
    const restartSpy = vi.spyOn(api, "restartComputerHelper").mockImplementation(
      () => new Promise((resolve, reject) => { restartQueue.push({ resolve, reject }); }),
    );

    const user = userEvent.setup();
    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();

    // Helper status row renders with title, Running pill, truncated bundle path tooltip, and Restart helper button.
    const helperRow = await screen.findByTestId("computer-helper-row");
    expect(within(helperRow).getByText("Orbyn Computer Use.app")).toBeVisible();
    expect(within(helperRow).getByText("Running")).toBeVisible();
    expect(within(helperRow).getByTitle(helperPath)).toBeVisible();

    // Ad-hoc banner and Screen Recording hint name Orbyn Computer Use.app.
    const adHocBanner = screen.getByTestId("ad-hoc-signing-banner");
    expect(adHocBanner).toHaveTextContent(/This local build of Orbyn Computer Use\.app is ad-hoc signed/i);
    expect(
      screen.getByText(
        "After turning it on for Orbyn Computer Use.app in System Settings, click Restart helper above.",
      ),
    ).toBeVisible();

    // Tauri shell status was never used to overwrite helper status.
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_status");

    // Helper mode must not render an ungrantable Microphone System Settings loop.
    expect(screen.queryByRole("button", { name: "Open System Settings for Microphone" })).toBeNull();
    expect(screen.getByText("Managed in Voice")).toBeVisible();

    // Clicking Open System Settings routes to POST /api/computer/permissions/open, not Tauri.
    await user.click(screen.getByRole("button", { name: "Open System Settings for Accessibility" }));
    expect(openPaneSpy).toHaveBeenCalledExactlyOnceWith("accessibility");
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_open_pane", expect.anything());
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_start_poll", expect.anything());

    // Clicking Restart helper disables it while in flight, refreshes permissions, and restores focus if dropped.
    const permCallsBeforeRestart = permissionsSpy.mock.calls.length;
    const restartBtn = within(helperRow).getByRole("button", { name: "Restart helper" });
    await user.click(restartBtn); expect(restartBtn).toBeDisabled();
    const tmp = document.createElement("button"); document.body.append(tmp); tmp.focus(); tmp.remove();
    restartQueue.shift()?.resolve({ installed: true, running: true, pid: 9912, bundle_id: "com.orbyn.computer-use", bundle_path: helperPath, ad_hoc_signed: true });
    await waitFor(() => expect(restartSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(permissionsSpy.mock.calls.length).toBeGreaterThan(permCallsBeforeRestart));
    await waitFor(() => expect(document.activeElement).toBe(restartBtn));

    // If Restart helper fails while focus moved externally, an inline error renders without stealing external focus.
    helperRunning = false; await user.click(restartBtn);
    const openSettingsBtn = screen.getByRole("button", { name: "Open System Settings for Accessibility" }); openSettingsBtn.focus();
    restartQueue.shift()?.reject(new Error("Helper launch failed"));
    expect(await within(helperRow).findByTestId("computer-helper-error")).toBeVisible();
    await waitFor(() => expect(within(helperRow).getByText("Stopped")).toBeVisible());
    expect(document.activeElement).toBe(openSettingsBtn);

    // Safety & interrupts exposes editable switches directly on Computer Use without calling Tauri safety configure on mount.
    const safetySection = screen.getByRole("region", { name: "Safety and interrupts" });
    expect(within(safetySection).getByRole("switch", { name: "Auto-pause on pointer movement" })).toBeChecked();
    expect(within(safetySection).getByRole("switch", { name: "Double-Esc panic abort" })).toBeChecked();
    expect(within(safetySection).queryByRole("link", { name: /Permissions & Safety/i })).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("computer_safety_configure", expect.anything());
  });

  it("pluralizes per-app consent rule counts naturally (0 rules, 1 rule)", async () => {
    render(<PluginsPage plugin="computer_use" />);
    const consent = await screen.findByRole("region", { name: "Per-app consent" });
    expect(within(consent).getByText("0 rules")).toBeVisible();
    expect(within(consent).queryByText(/rule\(s\)/)).toBeNull();
    usePluginsStore.setState({ grants: [{ app_id: "safari", bundle_or_aumid: "com.apple.Safari", display_name: "Safari", decision: "always_allow", updated_at: "2026-12-24T00:00:00Z" }] });
    expect(await within(consent).findByText("1 rule")).toBeVisible();
  });

  it("restores Computer Use mode radio focus after async save without stealing external focus", async () => {
    const saves: Array<(cfg: { enabled: boolean; mode: "off" | "guide_only" | "controlled"; pointer_pause: boolean; double_esc_abort: boolean }) => void> = [];
    vi.spyOn(api, "updateComputerConfig").mockImplementation(() => new Promise((r) => { saves.push(r); }));
    const user = userEvent.setup();
    render(<><button type="button">Outside</button><PluginsPage plugin="computer_use" /></>);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    const controlled = screen.getByRole("radio", { name: "Controlled" }); await user.click(controlled);
    const tmp = document.createElement("button"); document.body.append(tmp); tmp.focus(); tmp.remove();
    saves.shift()?.({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
    await waitFor(() => expect(controlled).toBeEnabled()); expect(document.activeElement).toBe(controlled);
    const off = screen.getByRole("radio", { name: "Off" }); await user.click(off);
    const outside = screen.getByRole("button", { name: "Outside" }); outside.focus();
    saves.shift()?.({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true });
    await waitFor(() => expect(off).toBeEnabled()); expect(document.activeElement).toBe(outside);
  });
});
