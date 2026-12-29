import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { useComputerControlStore } from "../../computer";
import { resetPluginsStore, usePluginsStore } from "../../plugins";
import { PermissionsSafetySection } from "./PermissionsSafetySection";

function clearTauriBridge() {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

describe("PermissionsSafetySection", () => {
  beforeEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    useComputerControlStore.getState().reset();
    installMockFetch();
  });

  afterEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    useComputerControlStore.getState().reset();
    useUi.setState({ snapshotExcludedApps: [] });
    vi.restoreAllMocks();
  });

  it("exposes #general-screen-recording anchor and delegates Computer Use safety toggles to Plugins › Computer Use", async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: true,
          microphone: true,
          all_granted: false,
          polling: false,
          panes: [],
        };
      }
      if (command === "computer_use_tcc_status") {
        return {
          supported: true,
          accessibility: false,
          screen_recording: true,
          all_granted: false,
          open: false,
        };
      }
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };

    const { container } = render(<PermissionsSafetySection />);

    const screenRecRow = container.querySelector("#general-screen-recording");
    expect(screenRecRow).not.toBeNull();
    expect(screenRecRow).toHaveTextContent("Screen Recording");
    expect(await screen.findByText("Granted")).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().permissions).not.toBeNull());

    expect(screen.getByRole("link", { name: "Configure" })).toHaveAttribute("href", "#/plugins/computer_use");
    expect(screen.queryByRole("switch", { name: "Auto-pause on pointer movement" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Double-Esc panic abort" })).toBeNull();
  });

  it("avoids duplicate Protected apps blocklist heading and omits duplicate Computer Use safety toggles", async () => {
    const { container } = render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    expect(screen.queryByRole("switch", { name: "Auto-pause on pointer movement" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Double-Esc panic abort" })).toBeNull();

    const headings = [...container.querySelectorAll("h2")].map((el) => el.textContent?.trim());
    expect(headings).not.toContain("Protected apps blocklist");
    expect(container.querySelector("#safety-protected-apps")).toHaveTextContent("Protected apps blocklist");
  });

  it("relocates focus when removing protected apps instead of dropping to body", async () => {
    const user = userEvent.setup();
    useUi.setState({ snapshotExcludedApps: ["1Password", "Keychain"] });
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    await user.click(screen.getByRole("button", { name: "Remove protected app 1Password" }));
    expect(screen.getByRole("button", { name: "Remove protected app Keychain" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Remove protected app Keychain" }));
    expect(screen.getByRole("textbox", { name: "Add protected app" })).toHaveFocus();
  });

  it("UX-151: places the full bundle ID example in wrapping aria-describedby helper text and keeps stored identifiers intact", async () => {
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    const input = screen.getByRole("textbox", { name: "Add protected app" });
    expect(input).toHaveAttribute("placeholder", "e.g. 1Password");
    const hintId = input.getAttribute("aria-describedby");
    expect(hintId).toBeTruthy();
    const hint = document.getElementById(hintId!);
    expect(hint).not.toBeNull();
    expect(hint).toHaveTextContent("com.agilebits.onepassword7");

    await user.type(input, "com.agilebits.onepassword7");
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual(["com.agilebits.onepassword7"]);
  });

  it("UX-531: rejects protected app identifiers over 255 characters without silently truncating", async () => {
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    const input = screen.getByRole("textbox", { name: "Add protected app" });
    const tooLong = `com.audit.${"a".repeat(246)}`;
    expect(tooLong.length).toBe(256);
    fireEvent.change(input, { target: { value: tooLong } });
    await user.click(screen.getByRole("button", { name: "Add app" }));

    expect(useUi.getState().snapshotExcludedApps).toEqual([]);
    expect(input).toHaveValue(tooLong);
    expect(input).toHaveAttribute("aria-invalid", "true");
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(/at most 255 characters/i);
    expect(input.getAttribute("aria-describedby")?.split(" ")).toContain(alert.id);

    const exact = tooLong.slice(0, 255);
    fireEvent.change(input, { target: { value: exact } });
    expect(screen.queryByRole("alert")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual([exact]);
    expect(input).toHaveValue("");
  });

  it("UX-532: announces capacity feedback at 64 apps, keeps the attempted entry, and allows adding after removing one", async () => {
    const user = userEvent.setup();
    useUi.setState({ snapshotExcludedApps: Array.from({ length: 63 }, (_, i) => `com.audit.app${i}`) });
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    const input = screen.getByRole("textbox", { name: "Add protected app" });
    await user.type(input, "com.audit.app63");
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toHaveLength(64);
    expect(screen.queryByRole("alert")).toBeNull();

    await user.type(input, "com.audit.overflow");
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toHaveLength(64);
    expect(input).toHaveValue("com.audit.overflow");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent(/at most 64 protected apps/i);

    await user.click(screen.getByRole("button", { name: "Remove protected app com.audit.app0" }));
    expect(useUi.getState().snapshotExcludedApps).toHaveLength(63);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(input).toHaveValue("com.audit.overflow");

    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toHaveLength(64);
    expect(useUi.getState().snapshotExcludedApps).toContain("com.audit.overflow");
    expect(input).toHaveValue("");
  });

  it("UX-138: announces one actionable alert when Grant Computer Access fails, keeps mode/grants unchanged, clears on retry, and separates unavailable vs unsupported", async () => {
    let grantCalls = 0;
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status") return { platform: "macos", accessibility: false, screen_recording: false, microphone: false, all_granted: false, polling: false, panes: [] };
      if (command === "computer_use_tcc_status") return { supported: true, open: false, accessibility: false, screen_recording: false, all_granted: false };
      if (command === "open_computer_use_grant_companion") {
        if (++grantCalls === 1) throw new Error("bridge failed");
        if (grantCalls === 2) return null;
        return { supported: true, open: true, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 };
      }
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    const { unmount } = render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().permissions).not.toBeNull());

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent(/Couldn’t open the Computer Access guide/i);
    expect(screen.getByText("Off by default")).toBeVisible();
    expect(screen.getByText("Not granted")).toBeVisible();
    expect(screen.getByRole("button", { name: "Grant Computer Access" })).toBeEnabled();

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    expect(await screen.findAllByRole("alert")).toHaveLength(1);

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("button", { name: "Companion open" })).toBeDisabled();
    unmount();

    useComputerControlStore.getState().reset();
    resetPluginsStore();
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: vi.fn(async (cmd: string) => (cmd === "computer_use_tcc_status" ? { supported: false, open: false, accessibility: false, screen_recording: false, all_granted: false } : null)),
    };
    const { unmount: unmountUnsupported } = render(<PermissionsSafetySection />);
    expect(await screen.findByText("Unsupported on this OS")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();
    expect(screen.queryByText("Desktop app")).toBeNull();
    unmountUnsupported();

    clearTauriBridge();
    useComputerControlStore.getState().reset();
    resetPluginsStore();
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    expect(screen.getByText("Desktop app")).toBeVisible();
    expect(screen.queryByText("Unsupported on this OS")).toBeNull();
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();
  });

  it("UX-139 & OC-18: surfaces pane_open_error and helper_error in Settings alert banners and lets users retry Step 2", async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status") return { platform: "macos", accessibility: true, screen_recording: false, microphone: false, all_granted: false, polling: false, panes: [] };
      if (command === "computer_use_tcc_status") return { supported: true, open: false, accessibility: true, screen_recording: false, all_granted: false, step: "screen_recording", step_index: 2, total_steps: 2, pane_open_error: "Could not open System Settings (Screen Recording)." };
      if (command === "open_computer_use_grant_companion") return { supported: true, open: true, accessibility: true, screen_recording: false, all_granted: false, step: "screen_recording", step_index: 2, total_steps: 2 };
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not open System Settings (Screen Recording).");
    const retry = screen.getByRole("button", { name: "Retry System Settings" });
    expect(retry).toBeEnabled();
    await user.click(retry);
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());

    act(() => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: false, accessibility: true, screen_recording: false, all_granted: false,
      step: "screen_recording", step_index: 2, total_steps: 2,
      helper_error: "Helper app unavailable.",
    }));
    expect(screen.getByRole("alert")).toHaveTextContent("Helper app unavailable.");
    expect(screen.getByTestId("safety-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Screen & System Audio Recording");
    expect(screen.getByRole("link", { name: "Configure Computer Use" })).toHaveAttribute("href", "#/plugins/computer_use");
  });

  it("UX-138 & UX-139: shows upfront step indicator first, dismisses guide with focus restoration, and avoids double alerts on event+reject", async () => {
    let openCalls = 0, finishRetry: (() => void) | null = null;
    const tcc = (open: boolean, ax = false) => ({ supported: true, open, accessibility: ax, screen_recording: false, all_granted: false, step: ax ? "screen_recording" : "accessibility", step_index: ax ? 2 : 1, total_steps: 2 });
    const emitErr = () => useComputerControlStore.getState().applyTccStatus({ ...tcc(false), pane_open_error: "System Settings did not open." });
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "computer_permissions_status") return { platform: "macos", accessibility: false, screen_recording: false, microphone: false, all_granted: false, polling: false, panes: [] };
      if (cmd === "computer_use_tcc_status") return tcc(false);
      if (cmd === "open_computer_use_grant_companion") {
        openCalls += 1;
        if (openCalls === 1) { emitErr(); throw new Error("System Settings did not open."); }
        if (openCalls === 2) return new Promise((_, reject) => { finishRetry = () => { emitErr(); reject(new Error("System Settings did not open.")); }; });
        if (openCalls === 3) return null;
        return tcc(true);
      }
      if (cmd === "close_computer_use_grant_companion") return tcc(false);
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);

    expect(await screen.findByTestId("safety-computer-tcc-steps")).toHaveTextContent("1/2 Accessibility → 2/2 Screen Recording");
    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const firstAlerts = await screen.findAllByRole("alert");
    const firstAlert = firstAlerts[0]!;
    expect(firstAlerts).toHaveLength(1);
    expect(firstAlert).toHaveTextContent("System Settings did not open.");
    expect(screen.getByTestId("safety-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Accessibility");
    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(firstAlert.isConnected).toBe(false);
    act(() => { finishRetry?.(); });
    const repeatAlert = await screen.findByRole("alert");
    expect(repeatAlert).not.toBe(firstAlert);
    expect(repeatAlert).toHaveTextContent("System Settings did not open.");
    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(/Couldn’t open the Computer Access guide/i));
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const dismiss = await screen.findByRole("button", { name: "Dismiss guide" });
    await waitFor(() => expect(document.activeElement).toBe(dismiss));
    await user.click(dismiss);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Dismiss guide" })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Grant Computer Access" })));
    act(() => useComputerControlStore.getState().applyTccStatus(tcc(false, true)));
    expect(screen.getByTestId("safety-computer-tcc-steps")).toHaveTextContent("✓ Accessibility → 2/2 Screen Recording");
  });

  it("UX-576: restores focus synchronously to Retry on second-step Screen Recording failure in Safety, supports repeated keyboard Retry, and preserves deliberate focus moves", async () => {
    let attempt = 0;
    const tccOpen = (ax: boolean) => ({
      supported: true, open: true, accessibility: ax, screen_recording: false, all_granted: false,
      step: ax ? "screen_recording" : "accessibility", step_index: ax ? 2 : 1, total_steps: 2,
    });
    const tccErr = (ax: boolean, msg: string) => ({
      supported: true, open: false, accessibility: ax, screen_recording: false, all_granted: false,
      step: ax ? "screen_recording" : "accessibility", step_index: ax ? 2 : 1, total_steps: 2, pane_open_error: msg,
    });
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "computer_permissions_status") return { platform: "macos", accessibility: false, screen_recording: false, microphone: false, all_granted: false, polling: false, panes: [] };
      if (cmd === "computer_use_tcc_status") return { supported: true, open: false, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 };
      if (cmd === "open_computer_use_grant_companion") {
        attempt += 1;
        if (attempt === 1) return tccOpen(false);
        if (attempt === 2) {
          useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings."));
          throw new Error("Could not open Screen Recording in System Settings.");
        }
        return tccOpen(true);
      }
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);

    const grantBtn = await screen.findByRole("button", { name: "Grant Computer Access" });
    grantBtn.focus();
    await user.keyboard("{Enter}");
    const dismissBtn = await screen.findByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(dismissBtn);

    // Second-step Screen Recording failure closes guide while Dismiss guide held focus.
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(screen.queryByRole("button", { name: "Dismiss guide" })).toBeNull();
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open Screen Recording in System Settings.");
    expect(screen.getByTestId("safety-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Screen & System Audio Recording");
    expect(screen.getByText("Off by default")).toBeVisible();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Keyboard Retry with repeated failure keeps focus on Retry System Settings.
    await user.keyboard("{Enter}");
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_computer_use_grant_companion", {}));
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open Screen Recording in System Settings.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Next keyboard Retry reopens guide; another step-2 failure restores focus again.
    await user.keyboard("{Enter}");
    await screen.findByRole("button", { name: "Dismiss guide" });
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Deliberate focus move to Add protected app is preserved when guide closes with error.
    await user.keyboard("{Enter}");
    await screen.findByRole("button", { name: "Dismiss guide" });
    const addAppInput = screen.getByRole("textbox", { name: "Add protected app" });
    addAppInput.focus();
    expect(document.activeElement).toBe(addAppInput);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(document.activeElement).toBe(addAppInput);

    // Blurring Dismiss guide to body before closure does not steal focus back.
    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    const dismissBeforeBlur = await screen.findByRole("button", { name: "Dismiss guide" });
    dismissBeforeBlur.blur();
    expect(document.activeElement).toBe(document.body);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(document.activeElement).toBe(document.body);
  });
});
