import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../test-support";
import { api } from "../api";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";
import { ComputerUsePage, formatAppDisplayName } from "./ComputerUsePage";

function clearTauriBridge() {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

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

  it("wires Auto-pause on pointer movement switch, shows ad-hoc signing banner, formats bundle IDs cleanly, preserves icons on decision change, and exposes Open floating pill on desktop", async () => {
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

    // 3. Pointer pause toggle is wired and interactive (no Unavailable dead row).
    const safetySection = screen.getByRole("region", { name: "Safety and interrupts" });
    expect(within(safetySection).queryByText(/Unavailable/i)).toBeNull();
    const pointerSwitch = within(safetySection).getByRole("switch", {
      name: "Auto-pause on pointer movement",
    });
    expect(pointerSwitch).toBeChecked();
    await user.click(pointerSwitch);
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.computer_use.pointer_pause).toBe(false),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("computer_safety_configure", {
        pointerPause: false,
        doubleEscAbort: true,
      }),
    );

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
});
