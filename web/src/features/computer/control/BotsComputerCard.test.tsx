import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { installMockFetch } from "../../../test-support";
import { BotsComputerCard } from "./BotsComputerCard";
import { ComputerControlBar } from "./ComputerControlBar";
import { COMPUTER_PREVIEW_THUMBNAIL_EVENT, COMPUTER_TCC_UPDATED_EVENT } from "./computerTccBridge";
import { useComputerControlStore } from "./useComputerControl";

const clearBridge = () => { delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__; };

describe("BotsComputerCard & live preview/TCC events (#4640)", () => {
  beforeEach(() => { clearBridge(); useComputerControlStore.getState().reset(); installMockFetch(); });
  afterEach(() => { clearBridge(); useComputerControlStore.getState().reset(); vi.restoreAllMocks(); });

  it("renders sleeping - - zZz bot thumbnail when Asleep and switches to live 192x120 preview when Awake", () => {
    const { rerender } = render(<BotsComputerCard desktopSupported accessibilityGranted screenRecordingGranted />);
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "asleep");
    expect(screen.getByTestId("bots-computer-state-pill")).toHaveTextContent("Asleep");
    expect(screen.getByTestId("bots-computer-asleep-thumb")).toHaveTextContent("- - zZz");
    expect(screen.queryByTestId("bots-computer-live-img")).toBeNull();
    act(() => {
      const s = useComputerControlStore.getState();
      s.syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
      s.setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
      s.applyPreviewThumbnail({ data_url: "data:image/jpeg;base64,/9j/2wBDAA==", width: 192, height: 120, awake: true, masked: false, app_name: "Safari", captured_at_ms: 1 });
    });
    rerender(<BotsComputerCard desktopSupported accessibilityGranted screenRecordingGranted />);
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "awake");
    expect(screen.getByTestId("bots-computer-state-pill")).toHaveTextContent("Awake");
    expect(screen.getByTestId("bots-computer-live-img")).toHaveAttribute("src", "data:image/jpeg;base64,/9j/2wBDAA==");
    expect(screen.getByRole("button", { name: "Pause" })).toBeVisible(); expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
  });

  it("masks preview when a protected app is frontmost, rejects non-data URLs, and clears on Asleep/disable", () => {
    render(<BotsComputerCard desktopSupported accessibilityGranted screenRecordingGranted />);
    act(() => {
      const s = useComputerControlStore.getState();
      s.setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
      s.applyPreviewThumbnail({ data_url: "https://evil.example/leak.jpg", width: 192, height: 120, awake: true, masked: false, captured_at_ms: 1 });
    });
    expect(useComputerControlStore.getState().previewThumbnailUrl).toBeNull();
    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: null, width: 192, height: 120, awake: true, masked: true, masked_reason: "Protected app active — preview masked", captured_at_ms: 2 }));
    expect(screen.queryByTestId("bots-computer-live-img")).toBeNull(); expect(screen.getByTestId("bots-computer-masked")).toHaveTextContent("Protected app active — preview masked");
    act(() => useComputerControlStore.getState().syncConfig({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true }));
    expect(useComputerControlStore.getState().previewMasked).toBe(false);
    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: "data:image/jpeg;base64,/9j/2wBDAA==", width: 192, height: 120, awake: true, masked: false, app_name: "StaleApp", captured_at_ms: 3 }));
    expect(useComputerControlStore.getState().activeAppName).toBeNull();
  });

  it("triggers 1-click Grant Computer Access companion and progresses 1/2 -> 2/2 -> Complete", async () => {
    const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => cmd === "open_computer_use_grant_companion"
      ? { supported: true, open: true, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2, helper_bundle_path: args?.helperBundlePath } : null);
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const onTccUpdated = vi.fn();
    render(<BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} helperBundlePath="/Applications/Orbyn Computer Use.app" onTccUpdated={onTccUpdated} />);
    expect(screen.getByTestId("bots-computer-tcc-steps")).toHaveTextContent("1/2 Accessibility → 2/2 Screen Recording");
    await userEvent.setup().click(screen.getByRole("button", { name: "Grant Computer Access" }));
    expect(invoke).toHaveBeenCalledWith("open_computer_use_grant_companion", { helperBundlePath: "/Applications/Orbyn Computer Use.app" });
    await waitFor(() => expect(onTccUpdated).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("button", { name: "Companion open" })).toBeDisabled(); expect(screen.getByRole("button", { name: "Dismiss guide" })).toBeVisible();
    act(() => useComputerControlStore.getState().applyTccStatus({ supported: true, open: true, accessibility: true, screen_recording: false, all_granted: false, step: "screen_recording", step_index: 2, total_steps: 2 }));
    expect(screen.getByTestId("bots-computer-tcc-steps")).toHaveTextContent("✓ Accessibility → 2/2 Screen Recording");
    act(() => useComputerControlStore.getState().applyTccStatus({ supported: true, open: false, accessibility: true, screen_recording: true, all_granted: true, step: "complete", step_index: 2, total_steps: 2 }));
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();
  });

  it("subscribes to computer:preview_thumbnail and computer:tcc_updated in ComputerControlBar", async () => {
    const listeners = new Map<string, (e: unknown) => void>();
    const cbs = new Map<number, (e: unknown) => void>();
    let nextId = 1;
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "plugin:event|listen" && typeof args?.event === "string") { const cb = cbs.get(args.handler as number); if (cb) listeners.set(args.event, cb); return args.handler; }
        return null;
      }),
      transformCallback: (cb: (e: unknown) => void) => { const id = nextId++; cbs.set(id, cb); return id; },
    };
    render(<ComputerControlBar disableConfigSync />);
    await waitFor(() => { expect(listeners.has(COMPUTER_PREVIEW_THUMBNAIL_EVENT)).toBe(true); expect(listeners.has(COMPUTER_TCC_UPDATED_EVENT)).toBe(true); });
    act(() => {
      useComputerControlStore.getState().setActiveApp({ appName: "Figma", appId: "figma" });
      listeners.get(COMPUTER_PREVIEW_THUMBNAIL_EVENT)!({ payload: { data_url: null, width: 192, height: 120, awake: true, masked: true, masked_reason: "Protected app active — preview masked", captured_at_ms: 42 } });
      listeners.get(COMPUTER_TCC_UPDATED_EVENT)!({ payload: { supported: true, open: false, accessibility: true, screen_recording: true, all_granted: true, step: "complete", step_index: 2, total_steps: 2 } });
    });
    expect(screen.getByTestId("computer-control-thumb-masked")).toBeVisible();
    expect(useComputerControlStore.getState().tccStatus?.all_granted).toBe(true);
  });

  it("wakes when enabled with granted permissions, preserves aspect ratio, shows unavailable hint, and acquires/releases cleanly", async () => {
    const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => ({ awake: true, ref_count: 1, fps: 1, width: 192, height: 120 }));
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    const count = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd).length;
    const { rerender, unmount } = render(<BotsComputerCard desktopSupported enabled={false} accessibilityGranted screenRecordingGranted />);
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "asleep");
    expect(count("computer_preview_acquire")).toBe(0);
    rerender(<BotsComputerCard desktopSupported enabled accessibilityGranted screenRecordingGranted={false} />);
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "asleep");
    expect(count("computer_preview_acquire")).toBe(0);
    act(() => useComputerControlStore.getState().syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true }));
    rerender(<BotsComputerCard desktopSupported enabled accessibilityGranted screenRecordingGranted />);
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "awake");
    expect(count("computer_preview_acquire")).toBe(1);
    const hint = "Grant Screen Recording to Orbyn Engineering to enable live preview.";
    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: null, width: 192, height: 120, awake: true, masked: false, unavailable_reason: hint, captured_at_ms: 98 }));
    expect(screen.getByTestId("bots-computer-unavailable")).toHaveTextContent("Preview unavailable");
    expect(screen.getAllByText(hint)).toHaveLength(1);
    expect(screen.queryByText("Live preview ready")).toBeNull();
    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: "data:image/jpeg;base64,/9j/2wBDAA==", width: 192, height: 108, awake: true, masked: false, app_name: "Safari", captured_at_ms: 99 }));
    expect(screen.queryByTestId("bots-computer-unavailable")).toBeNull();
    const img = screen.getByTestId("bots-computer-live-img");
    expect(img).toHaveAttribute("width", "192"); expect(img).toHaveAttribute("height", "108");
    Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
    act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(count("computer_preview_release")).toBe(1);
    Object.defineProperty(document, "visibilityState", { configurable: true, value: "visible" });
    act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(count("computer_preview_acquire")).toBe(2);
    await act(async () => { await useComputerControlStore.getState().pause("User paused"); });
    expect(screen.getByTestId("bots-computer-card")).toHaveAttribute("data-computer-state", "asleep");
    expect(count("computer_preview_release")).toBe(2);
    await act(async () => { await useComputerControlStore.getState().resume(); });
    expect(count("computer_preview_acquire")).toBe(3);
    unmount();
    expect(count("computer_preview_release")).toBe(3);
  });

  it("preserves guide button focus when opening or dismissing the companion and never steals external focus", async () => {
    const tcc = (open: boolean) => ({ supported: true, open, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 });
    let resolveOpen: ((v: unknown) => void) | null = null;
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "open_computer_use_grant_companion") return new Promise((resolve) => { resolveOpen = resolve; });
      if (cmd === "close_computer_use_grant_companion") return tcc(false);
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };

    const user = userEvent.setup();
    render(<><button type="button">External action</button><BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} /></>);

    const grantBtn = screen.getByRole("button", { name: "Grant Computer Access" });
    await user.click(grantBtn);
    expect(grantBtn).toBeDisabled();
    act(() => { resolveOpen?.(tcc(true)); });

    const dismissBtn = await screen.findByRole("button", { name: "Dismiss guide" });
    await waitFor(() => expect(document.activeElement).toBe(dismissBtn));

    // Dismissing unmounts Dismiss guide and restores focus to Grant Computer Access.
    await user.click(dismissBtn);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Dismiss guide" })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Grant Computer Access" })));

    // If user moves focus externally while opening is in flight, focus is not stolen.
    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const external = screen.getByRole("button", { name: "External action" });
    external.focus();
    expect(document.activeElement).toBe(external);
    act(() => { resolveOpen?.(tcc(true)); });
    await screen.findByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(external);
  });

  it("UX-138: announces an actionable alert when Grant Computer Access rejects or returns null, keeps state unchanged, and clears on retry", async () => {
    let attempt = 0;
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd !== "open_computer_use_grant_companion") return null;
      if (++attempt === 1) throw new Error("helper unavailable");
      if (attempt === 2) return null;
      return { supported: true, open: true, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 };
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />);

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent(/Couldn’t open the Computer Access guide/i);
    expect(useComputerControlStore.getState().config.mode).toBe("off");
    expect(useComputerControlStore.getState().tccStatus).toBeNull();
    expect(screen.getByRole("button", { name: "Grant Computer Access" })).toBeEnabled();

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    expect(await screen.findAllByRole("alert")).toHaveLength(1);
    expect(useComputerControlStore.getState().tccStatus).toBeNull();

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("button", { name: "Companion open" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Dismiss guide" })).toBeVisible();
  });

  it("UX-146 & UX-138: distinguishes unavailable, asleep, awake, and unsupported states without unmeasured numeric claims", () => {
    const { rerender } = render(<BotsComputerCard desktopSupported={false} accessibilityGranted={false} screenRecordingGranted={false} />);
    const card = screen.getByTestId("bots-computer-card");
    expect(card).toHaveAttribute("data-computer-state", "unavailable");
    const pill = screen.getByTestId("bots-computer-state-pill");
    expect(pill).toHaveAttribute("role", "status");
    expect(pill).toHaveAttribute("aria-live", "polite");
    expect(pill).toHaveTextContent("Unavailable");
    expect(screen.getByTestId("bots-computer-unavailable-state")).toHaveTextContent("Desktop app required");
    expect(screen.queryByTestId("bots-computer-asleep-thumb")).toBeNull();
    expect(card.textContent).not.toMatch(/Asleep|Screen blanked|0%\s*CPU|1\s*fps/i);
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();

    rerender(<BotsComputerCard desktopSupported backendDisconnected enabled={false} accessibilityGranted={false} screenRecordingGranted={false} />);
    expect(card).toHaveAttribute("data-computer-state", "disconnected");
    expect(pill).toHaveTextContent("Disconnected");
    expect(screen.getByTestId("bots-computer-disconnected-state")).toHaveTextContent("Backend disconnected");
    expect(card).toHaveTextContent("Backend disconnected. Reconnect to check desktop control status.");
    expect(card.textContent).not.toMatch(/Asleep|0%\s*CPU|1\s*fps/i);
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();

    rerender(<BotsComputerCard desktopSupported enabled={false} accessibilityGranted screenRecordingGranted />);
    expect(card).toHaveAttribute("data-computer-state", "asleep");
    expect(pill).toHaveTextContent("Asleep");
    expect(card.textContent).not.toMatch(/0%\s*CPU|1\s*fps|\d+%/i);

    act(() => {
      const s = useComputerControlStore.getState();
      s.syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
      s.setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
    });
    rerender(<BotsComputerCard desktopSupported enabled accessibilityGranted screenRecordingGranted />);
    expect(card).toHaveAttribute("data-computer-state", "awake");
    expect(pill).toHaveTextContent("Awake");
    expect(card.textContent).not.toMatch(/1\s*fps|0%\s*CPU/i);

    act(() => {
      const s = useComputerControlStore.getState();
      s.syncConfig({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true });
      s.applyTccStatus({ supported: false, open: false, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 });
    });
    rerender(<BotsComputerCard desktopSupported enabled={false} accessibilityGranted={false} screenRecordingGranted={false} />);
    expect(card).toHaveAttribute("data-computer-state", "unavailable");
    expect(pill).toHaveTextContent("Unavailable");
    expect(screen.getByTestId("bots-computer-unavailable-state")).toHaveTextContent("Not supported on this platform");
    expect(screen.getByTestId("bots-computer-unsupported")).toHaveTextContent(/isn’t supported on this device/i);
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();
  });

  it("UX-413: deduplicates preview unavailable copy across generic, specific, masked, and returning states without leaking protected apps", () => {
    const { container } = render(<BotsComputerCard desktopSupported enabled accessibilityGranted screenRecordingGranted />);
    act(() => {
      const s = useComputerControlStore.getState();
      s.syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
      s.setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
      s.applyPreviewThumbnail({ data_url: null, width: 192, height: 120, awake: true, masked: false, unavailable_reason: "Preview unavailable", captured_at_ms: 1 });
    });
    expect(screen.getByTestId("bots-computer-unavailable")).toHaveTextContent("Preview unavailable");
    expect(screen.getAllByText("Preview unavailable")).toHaveLength(1);
    const detail = container.querySelector(".bots-computer-detail");
    expect(detail).toHaveTextContent(/temporarily unavailable/i);
    expect(detail?.textContent).not.toBe("Preview unavailable");

    const specific = "Screen capture permission needs a quick restart of Orbyn.";
    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: null, width: 192, height: 120, awake: true, masked: false, unavailable_reason: specific, captured_at_ms: 2 }));
    expect(screen.getByTestId("bots-computer-unavailable")).toHaveTextContent("Preview unavailable");
    expect(screen.getAllByText(specific)).toHaveLength(1);

    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: null, width: 192, height: 120, awake: true, masked: true, masked_reason: "Protected app active — preview masked", app_name: "1Password", captured_at_ms: 3 }));
    expect(screen.getByTestId("bots-computer-masked")).toHaveTextContent("Protected app active — preview masked");
    expect(detail).toHaveTextContent("Screen preview paused while a protected app is frontmost.");
    expect(container.textContent).not.toContain("1Password");

    act(() => useComputerControlStore.getState().applyPreviewThumbnail({ data_url: "data:image/jpeg;base64,/9j/2wBDAA==", width: 192, height: 120, awake: true, masked: false, app_name: "Safari", captured_at_ms: 4 }));
    expect(screen.queryByTestId("bots-computer-unavailable")).toBeNull();
    expect(screen.getByTestId("bots-computer-live-img")).toBeVisible();
    expect(detail).toHaveTextContent("Active in Safari · Privacy-safe preview.");
  });

  it("UX-139 & OC-18: surfaces pane_open_error and helper_error from background TCC updates, allows retry, and clears when resolved", async () => {
    const invoke = vi.fn(async (cmd: string) => cmd === "open_computer_use_grant_companion"
      ? { supported: true, open: true, accessibility: true, screen_recording: false, all_granted: false, step: "screen_recording", step_index: 2, total_steps: 2 } : null);
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />);

    act(() => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: false, accessibility: true, screen_recording: false, all_granted: false,
      step: "screen_recording", step_index: 2, total_steps: 2,
      pane_open_error: "Could not open System Settings (Screen Recording). Open manually, or retry.",
    }));
    expect(screen.getByTestId("bots-computer-tcc-steps")).toHaveTextContent("✓ Accessibility → 2/2 Screen Recording");
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open System Settings (Screen Recording). Open manually, or retry.");
    const retry = screen.getByRole("button", { name: "Retry System Settings" });
    expect(retry).toBeEnabled();
    await user.click(retry);
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("button", { name: "Companion open" })).toBeDisabled();

    act(() => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: false, accessibility: false, screen_recording: false, all_granted: false,
      step: "accessibility", step_index: 1, total_steps: 2,
      helper_error: "Computer Use helper bundle is missing or unsigned.",
    }));
    expect(screen.getByRole("alert")).toHaveTextContent("Computer Use helper bundle is missing or unsigned.");
  });

  it("UX-138: announces once on event+reject, remounts alert on same-message retry, clears stale error, and offers manual fallback", async () => {
    let call = 0, finishRetry: (() => void) | null = null;
    const emitPaneErr = () => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: false, accessibility: false, screen_recording: false, all_granted: false,
      step: "accessibility", step_index: 1, total_steps: 2, pane_open_error: "Could not open System Settings (Accessibility).",
    });
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd !== "open_computer_use_grant_companion") return null;
      if (++call === 1) { emitPaneErr(); throw new Error("Could not open System Settings (Accessibility)."); }
      if (call === 2) return new Promise((_, reject) => { finishRetry = () => { emitPaneErr(); reject(new Error("Could not open System Settings (Accessibility).")); }; });
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const onOpenManualSettings = vi.fn();
    const user = userEvent.setup();
    render(<BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} onOpenManualSettings={onOpenManualSettings} />);

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const firstAlerts = await screen.findAllByRole("alert");
    const firstAlert = firstAlerts[0]!;
    expect(firstAlerts).toHaveLength(1);
    expect(firstAlert).toHaveTextContent("Could not open System Settings (Accessibility).");
    expect(screen.getByTestId("bots-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Accessibility");
    await user.click(screen.getByRole("button", { name: "Open System Settings" }));
    expect(onOpenManualSettings).toHaveBeenCalledExactlyOnceWith("accessibility");
    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(firstAlert.isConnected).toBe(false);
    act(() => { finishRetry?.(); });
    const repeatAlert = await screen.findByRole("alert");
    expect(repeatAlert).not.toBe(firstAlert);
    expect(repeatAlert).toHaveTextContent("Could not open System Settings (Accessibility).");
    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(/Couldn’t open the Computer Access guide/i));
    expect(screen.getAllByRole("alert")).toHaveLength(1);
  });

  it("UX-576: restores focus synchronously to Retry when second-step or first-step failure closes guide while Dismiss guide held focus, supports repeated keyboard Retry, and preserves deliberate focus moves", async () => {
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
      if (cmd !== "open_computer_use_grant_companion") return null;
      attempt += 1;
      if (attempt === 1) return tccOpen(false);
      if (attempt === 2) {
        useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings."));
        throw new Error("Could not open Screen Recording in System Settings.");
      }
      return tccOpen(true);
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<><button type="button">External action</button><BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} /></>);

    const grantBtn = screen.getByRole("button", { name: "Grant Computer Access" });
    grantBtn.focus();
    await user.keyboard("{Enter}");
    const dismissBtn = await screen.findByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(dismissBtn);

    // Second-step Screen Recording failure closes guide while Dismiss guide owns focus.
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(screen.queryByRole("button", { name: "Dismiss guide" })).toBeNull();
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open Screen Recording in System Settings.");
    expect(screen.getByTestId("bots-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Screen & System Audio Recording");
    expect(useComputerControlStore.getState().config.mode).toBe("off");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Keyboard Enter activates Retry; repeated failure keeps focus on Retry System Settings.
    await user.keyboard("{Enter}");
    await waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open Screen Recording in System Settings.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Second keyboard Retry reopens guide; step-1 Accessibility failure also returns focus to Retry.
    await user.keyboard("{Enter}");
    const reopenedDismiss = await screen.findByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(reopenedDismiss);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(false, "Could not open Accessibility in System Settings.")));
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open Accessibility in System Settings.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Reopen and verify OS window blur (activeElement stays on Dismiss guide) preserves step-2 Retry focus.
    await user.keyboard("{Enter}");
    const windowBlurDismiss = await screen.findByRole("button", { name: "Dismiss guide" });
    act(() => { windowBlurDismiss.dispatchEvent(new FocusEvent("blur")); });
    expect(document.activeElement).toBe(windowBlurDismiss);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Deliberate focus move to an external control is never stolen when the guide closes on error.
    await user.keyboard("{Enter}");
    await screen.findByRole("button", { name: "Dismiss guide" });
    const external = screen.getByRole("button", { name: "External action" });
    external.focus();
    expect(document.activeElement).toBe(external);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(true, "Could not open Screen Recording in System Settings.")));
    expect(document.activeElement).toBe(external);

    // If the user blurred Dismiss guide to body before closure, focus stays on body.
    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    const dismissBeforeBlur = await screen.findByRole("button", { name: "Dismiss guide" });
    dismissBeforeBlur.blur();
    expect(document.activeElement).toBe(document.body);
    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(false, "Could not open Accessibility in System Settings.")));
    expect(document.activeElement).toBe(document.body);
  });

  it("UX-576: does not move focus into a hidden or inert host container when guide closes on error", async () => {
    const invoke = vi.fn(async (cmd: string) => cmd === "open_computer_use_grant_companion"
      ? { supported: true, open: true, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2 } : null);
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    const { rerender } = render(
      <>
        <button type="button">Overlay action</button>
        <div data-testid="card-host">
          <BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />
        </div>
      </>,
    );

    await user.click(screen.getByRole("button", { name: "Grant Computer Access" }));
    const dismissBtn = await screen.findByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(dismissBtn);

    // Host becomes inert behind an overlay; closing the guide on error must not focus inside inert.
    rerender(
      <>
        <button type="button">Overlay action</button>
        <div data-testid="card-host" inert>
          <BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />
        </div>
      </>,
    );
    act(() => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: false, accessibility: true, screen_recording: false, all_granted: false,
      step: "screen_recording", step_index: 2, total_steps: 2,
      pane_open_error: "Could not open Screen Recording in System Settings.",
    }));
    const inertRetry = screen.getByRole("button", { name: "Retry System Settings" });
    expect(document.activeElement).not.toBe(inertRetry);

    // Host is hidden (e.g. Shell keeps ComputerUsePage mounted while Settings is active); must not focus inside hidden.
    act(() => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: true, accessibility: false, screen_recording: false, all_granted: false,
      step: "accessibility", step_index: 1, total_steps: 2,
    }));
    rerender(
      <>
        <button type="button">Overlay action</button>
        <div data-testid="card-host">
          <BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />
        </div>
      </>,
    );
    screen.getByRole("button", { name: "Dismiss guide" }).focus();
    rerender(
      <>
        <button type="button">Overlay action</button>
        <div data-testid="card-host" hidden>
          <BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />
        </div>
      </>,
    );
    act(() => useComputerControlStore.getState().applyTccStatus({
      supported: true, open: false, accessibility: true, screen_recording: false, all_granted: false,
      step: "screen_recording", step_index: 2, total_steps: 2,
      pane_open_error: "Could not open Screen Recording in System Settings.",
    }));
    const hiddenRetry = screen.getByRole("button", { name: "Retry System Settings", hidden: true });
    expect(document.activeElement).not.toBe(hiddenRetry);
  });

  it("UX-623: keeps Plugins card scroll untouched when Dismiss guide fits and reveals clipped guide button under zoom", async () => {
    const origWidth = window.innerWidth;
    const origHeight = window.innerHeight;
    const origZoom = document.documentElement.style.getPropertyValue("zoom");
    const setViewport = (width: number, height: number, zoom: string) => {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
      document.documentElement.style.setProperty("zoom", zoom);
    };

    const tcc = (open: boolean) => ({
      supported: true, open, accessibility: false, screen_recording: false, all_granted: false,
      step: "accessibility", step_index: 1, total_steps: 2,
    });
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "open_computer_use_grant_companion") return tcc(true);
      if (cmd === "close_computer_use_grant_companion") return tcc(false);
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };

    try {
      setViewport(1400, 760, "");
      const user = userEvent.setup();
      const { container } = render(
        <div className="main" style={{ overflowY: "auto" }}>
          <BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} />
        </div>,
      );
      const scroller = container.querySelector<HTMLElement>(".main")!;
      let scrollTop = 50;
      Object.defineProperty(scroller, "clientHeight", {
        configurable: true,
        get: () => (document.documentElement.style.getPropertyValue("zoom") === "1.25" ? 788 / 1.25 : 704),
      });
      Object.defineProperty(scroller, "scrollHeight", { configurable: true, get: () => 1200 });
      Object.defineProperty(scroller, "scrollTop", {
        configurable: true,
        get: () => scrollTop,
        set: (v: number) => { scrollTop = Math.max(0, v); },
      });

      const grantContentTop = 584.84 + 50;
      const dismissContentTop = 636.84 + 50;
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const scale = document.documentElement.style.getPropertyValue("zoom") === "1.25" ? 1.25 : 1;
        if (this === scroller) {
          return new DOMRect(0, 56, window.innerWidth, scale === 1.25 ? 788 : 704);
        }
        const label = this.textContent?.trim();
        if (this.tagName === "BUTTON" && (label === "Grant Computer Access" || label === "Companion open")) {
          return new DOMRect(16 * scale, (grantContentTop - scrollTop) * scale, 180 * scale, 44 * scale);
        }
        if (this.tagName === "BUTTON" && label === "Dismiss guide") {
          return new DOMRect(16 * scale, (dismissContentTop - scrollTop) * scale, 140 * scale, 44 * scale);
        }
        return new DOMRect(0, 0, 0, 0);
      });

      // Control: at zoom 1.0 (584.84..628.84 and 636.84..680.84 inside 56..760), opening and dismissing do not scroll.
      screen.getByRole("button", { name: "Grant Computer Access" }).focus();
      await user.keyboard("{Enter}");
      expect(document.activeElement).toBe(await screen.findByRole("button", { name: "Dismiss guide" }));
      expect(scrollTop).toBe(50);

      await user.keyboard("{Enter}");
      expect(document.activeElement).toBe(await screen.findByRole("button", { name: "Grant Computer Access" }));
      expect(scrollTop).toBe(50);

      // Zoom 1.25 at 390x844: Dismiss guide clips past bottom (796.05..851.05) -> scrolls in local CSS px to reveal outline.
      setViewport(390, 844, "1.25");
      screen.getByRole("button", { name: "Grant Computer Access" }).focus();
      await user.keyboard("{Enter}");
      const dismissBtn = await screen.findByRole("button", { name: "Dismiss guide" });
      expect(document.activeElement).toBe(dismissBtn);
      expect(scrollTop).toBeGreaterThan(50);
      expect(dismissBtn.getBoundingClientRect().bottom + 4 * 1.25).toBeLessThanOrEqual(844);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: origWidth });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: origHeight });
      if (origZoom) document.documentElement.style.setProperty("zoom", origZoom);
      else document.documentElement.style.removeProperty("zoom");
    }
  });

  it("UX-626: groups concise error and wrapping manual path together before Open System Settings across retries", async () => {
    const tccErr = (ax: boolean, msg: string) => ({
      supported: true, open: false, accessibility: ax, screen_recording: false, all_granted: false,
      step: ax ? "screen_recording" : "accessibility", step_index: ax ? 2 : 1, total_steps: 2, pane_open_error: msg,
    });
    const invoke = vi.fn(async (cmd: string) => (cmd === "open_computer_use_grant_companion" ? tccErr(true, "Could not open Screen Recording in System Settings.") : null));
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const user = userEvent.setup();
    render(<BotsComputerCard desktopSupported accessibilityGranted={false} screenRecordingGranted={false} onOpenManualSettings={vi.fn()} />);

    act(() => useComputerControlStore.getState().applyTccStatus(tccErr(false, "Could not open Accessibility in System Settings.")));
    const errorEl = screen.getByTestId("bots-computer-grant-error");
    const manualEl = screen.getByTestId("bots-computer-manual-path");
    const openBtn = screen.getByRole("button", { name: "Open System Settings" });
    expect(errorEl.parentElement).toBe(manualEl.parentElement);
    expect(manualEl.compareDocumentPosition(openBtn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Retry System Settings" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not open Screen Recording in System Settings.");
    expect(screen.getByTestId("bots-computer-manual-path")).toHaveTextContent("System Settings → Privacy & Security → Screen & System Audio Recording");
    const css = readFileSync(join(process.cwd(), "src/features/computer/control/botsComputerCard.css"), "utf8");
    expect(css).toMatch(/\.bots-computer-error\s*\{[^}]*overflow-wrap:\s*anywhere;\s*white-space:\s*normal;/);
    expect(css).toMatch(/\.bots-computer-manual-path\s*\{[^}]*overflow-wrap:\s*anywhere;\s*white-space:\s*normal;/);
    expect(css).toMatch(/@media \(max-width:\s*640px\)\s*\{[\s\S]*\.bots-computer-card:not\(\[data-computer-state="awake"\]\) \.bots-computer-stage/);
  });
});
