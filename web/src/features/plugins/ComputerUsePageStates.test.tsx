import { readFileSync } from "node:fs";
import { join } from "node:path";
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

  it("UX-626: keeps concise alert and wrapping manual path paired with Retry on ComputerUsePage across both steps, retries, and intentional focus moves", async () => {
    let attempt = 0;
    const tccErr = (ax: boolean, msg: string) => ({
      supported: true, open: false, accessibility: ax, screen_recording: false, all_granted: false,
      step: ax ? "screen_recording" : "accessibility", step_index: ax ? 2 : 1, total_steps: 2, pane_open_error: msg,
    });
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "computer_permissions_status" || cmd === "computer_permissions_stop_poll") {
        return { platform: "macos", accessibility: false, screen_recording: false, microphone: false, all_granted: false, polling: false, panes: [] };
      }
      if (cmd === "open_computer_use_grant_companion") {
        attempt += 1;
        return attempt === 1
          ? tccErr(false, "Could not open Accessibility in System Settings.")
          : tccErr(true, "Could not open Screen Recording in System Settings.");
      }
      return cmd === "plugin:event|listen" ? 99 : null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<ComputerUsePage />);
    await waitFor(() => expect(usePluginsStore.getState().permissions?.supported).toBe(true));

    // Initial step-1 failure pairs Retry, concise role="alert", and manual path ahead of Open System Settings.
    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const retryBtn = await screen.findByRole("button", { name: "Retry System Settings" });
    const alert = screen.getByTestId("bots-computer-grant-error");
    const manualPath = screen.getByTestId("bots-computer-manual-path");
    const openBtn = screen.getByRole("button", { name: "Open System Settings" });
    expect(alert).toHaveAttribute("role", "alert");
    expect(alert).toHaveTextContent("Could not open Accessibility in System Settings.");
    expect(manualPath).toHaveTextContent("System Settings → Privacy & Security → Accessibility");
    expect(retryBtn.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(alert.parentElement).toBe(manualPath.parentElement);
    expect(manualPath.compareDocumentPosition(openBtn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    // Retry advances to step-2 Screen Recording failure with updated manual path.
    await user.click(retryBtn);
    await waitFor(() => expect(screen.getByTestId("bots-computer-grant-error")).toHaveTextContent("Could not open Screen Recording in System Settings."));
    expect(screen.getByTestId("bots-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Screen & System Audio Recording");

    // Intentional focus move away from Retry is preserved when another failure arrives.
    const appIdInput = screen.getByRole("textbox", { name: "App ID" });
    appIdInput.focus();
    expect(document.activeElement).toBe(appIdInput);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Screen Recording pane still blocked.")));
    expect(document.activeElement).toBe(appIdInput);
    expect(screen.getByTestId("bots-computer-grant-error")).toHaveTextContent("Screen Recording pane still blocked.");
    expect(screen.getByTestId("bots-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Screen & System Audio Recording");

    // CSS wraps long manual directions and compacts non-awake stage on narrow screens.
    const css = readFileSync(join(process.cwd(), "src/features/computer/control/botsComputerCard.css"), "utf8");
    expect(css).toMatch(/\.bots-computer-error\s*\{[^}]*overflow-wrap:\s*anywhere;\s*white-space:\s*normal;/);
    expect(css).toMatch(/\.bots-computer-manual-path\s*\{[^}]*overflow-wrap:\s*anywhere;\s*white-space:\s*normal;/);
  });
});
