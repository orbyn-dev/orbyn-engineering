import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, withTauriBridge as clearTauriBridge } from "../../test-support";
import { useComputerControlStore } from "../computer";
import { ApiFailure, NETWORK_ERROR } from "./api";
import { resetPluginsStore, usePluginsStore } from "./state/pluginsStore";
import { ComputerUsePage } from "./pages/ComputerUsePage";

describe("ComputerUsePage UX-146 & UX-138 states", () => {
  beforeEach(() => { clearTauriBridge(); resetPluginsStore(); useComputerControlStore.getState().reset(); installMockFetch(); });
  afterEach(() => { clearTauriBridge(); resetPluginsStore(); useComputerControlStore.getState().reset(); vi.restoreAllMocks(); });

  it("reports Unavailable when unsupported, Disconnected only on NETWORK_ERROR, transitions Asleep->Awake, and wires manual fallback", async () => {
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "computer_permissions_status" || cmd === "computer_permissions_stop_poll") {
        return { platform: "macos", accessibility: false, screen_recording: false, microphone: true, all_granted: false, polling: false, panes: [] };
      }
      return cmd === "plugin:event|listen" ? 99 : null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke, transformCallback: () => 1 };
    const openPaneSpy = vi.spyOn(usePluginsStore.getState(), "openPermissionPane").mockResolvedValue(true);
    const user = userEvent.setup();
    render(<ComputerUsePage />);
    await waitFor(() => expect(usePluginsStore.getState().permissions?.supported).toBe(true));

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    expect(await screen.findByTestId("bots-computer-grant-error")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Open System Settings" }));
    expect(openPaneSpy).toHaveBeenCalledExactlyOnceWith("accessibility");

    usePluginsStore.setState({ error: new ApiFailure("desktop_bridge", "Bridge hiccup", 0) });
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "asleep");
    usePluginsStore.setState({ error: new ApiFailure("http_400", "Validation failed", 400) });
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "asleep");

    usePluginsStore.setState({ error: new ApiFailure(NETWORK_ERROR, "Daemon offline", 0) });
    await waitFor(() => expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "disconnected"));
    expect(screen.getByTestId("bots-computer-state-pill")).toHaveTextContent("Disconnected");

    act(() => {
      usePluginsStore.setState({ error: null });
      useComputerControlStore.getState().applyTccStatus({ supported: true, open: false, accessibility: true, screen_recording: true, all_granted: true, step: "complete", step_index: 2, total_steps: 2 });
      useComputerControlStore.getState().setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
    });
    await waitFor(() => expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "awake"));
    expect(screen.getByTestId("bots-computer-state-pill")).toHaveTextContent("Awake");

    act(() => { useComputerControlStore.getState().applyTccStatus({ supported: false, open: false, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 }); });
    await waitFor(() => expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "unavailable"));
  });

  it("UX-576: restores focus to Retry System Settings on ComputerUsePage when step-2 Screen Recording failure closes the guide", async () => {
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "computer_permissions_status" || cmd === "computer_permissions_stop_poll") {
        return { platform: "macos", accessibility: false, screen_recording: false, microphone: false, all_granted: false, polling: false, panes: [] };
      }
      if (cmd === "open_computer_use_grant_companion") {
        return { supported: true, open: true, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 };
      }
      return cmd === "plugin:event|listen" ? 99 : null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke, transformCallback: () => 1 };
    const user = userEvent.setup();
    render(<ComputerUsePage />);

    const grantBtn = await screen.findByRole("button", { name: "Grant Computer Access" });
    grantBtn.focus();
    await user.keyboard("{Enter}");
    const dismissBtn = await screen.findByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(dismissBtn);

    act(() => {
      useComputerControlStore.getState().applyTccStatus({
        supported: true, open: false, accessibility: true, screen_recording: false, all_granted: false,
        step: "screen_recording", step_index: 2, total_steps: 2,
        pane_open_error: "Could not open Screen Recording in System Settings.",
      });
    });

    expect(screen.getByTestId("bots-computer-grant-error")).toHaveTextContent("Could not open Screen Recording in System Settings.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));
    expect(screen.getByRole("radio", { name: "Off" })).toHaveAttribute("aria-checked", "true");
  });
});
