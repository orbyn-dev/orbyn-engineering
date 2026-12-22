import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../test-support";
import { api } from "../api";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";
import { ComputerUsePage } from "./ComputerUsePage";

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

    // Polling takes over the single permissions subscription (page tears down its idle listener).
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", {
        event: "computer:permissions_updated",
        eventId: 71,
      }),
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
});
