import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, withTauriBridge as clearTauriBridge } from "../../../test-support";
import { COMPUTER_ABORTED_EVENT, COMPUTER_PREVIEW_THUMBNAIL_EVENT, ComputerControlBar, useComputerControlStore } from "../../computer";
import { api } from "../api";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";

type Cfg = { enabled: boolean; mode: "off" | "guide_only" | "controlled"; pointer_pause: boolean; double_esc_abort: boolean };

describe("Computer Use stop ordering & preview teardown (UX-410 & UX-441)", () => {
  beforeEach(() => { clearTauriBridge(); resetPluginsStore(); useComputerControlStore.getState().reset(); installMockFetch(); });
  afterEach(() => { clearTauriBridge(); resetPluginsStore(); useComputerControlStore.getState().reset(); vi.restoreAllMocks(); });

  it.each(["button", "double-esc", "shell-abort"] as const)(
    "%s stop invalidates delayed Guide reply, blocks held/late preview re-entry, preserves settings, and allows fresh Wake",
    async (stopPath) => {
      const listeners = new Map<string, (e: unknown) => void>();
      const cbs = new Map<number, (e: unknown) => void>();
      let nextCb = 1;
      const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "plugin:event|listen" && typeof args?.event === "string") {
          const cb = cbs.get(args.handler as number);
          if (cb) listeners.set(args.event, cb);
          return args.handler;
        }
        return cmd === "computer_permissions_status" || cmd === "computer_permissions_stop_poll"
          ? { platform: "macos", accessibility: true, screen_recording: true, microphone: true, all_granted: true, polling: false, panes: [] }
          : null;
      });
      (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
        invoke,
        transformCallback: (cb: (e: unknown) => void) => { const id = nextCb++; cbs.set(id, cb); return id; },
        unregisterCallback: (id: number) => { cbs.delete(id); },
      };

      const pending: { guide_only: Array<(c: Cfg) => void>; off: Array<(c: Cfg) => void> } = { guide_only: [], off: [] };
      vi.spyOn(api, "updateComputerConfig").mockImplementation((cfg) =>
        cfg.mode === "controlled" ? Promise.resolve(cfg) : new Promise<Cfg>((resolve) => { pending[cfg.mode as "guide_only" | "off"].push(() => resolve(cfg)); }),
      );
      vi.spyOn(api, "listComputerGrants").mockResolvedValue([
        { app_id: "com.apple.Safari", bundle_or_aumid: "com.apple.Safari", display_name: "Safari", decision: "always_allow", updated_at: "2026-12-28T00:00:00Z" },
      ]);
      const emitThumb = (tag: string, at: number) => act(() => {
        listeners.get(COMPUTER_PREVIEW_THUMBNAIL_EVENT)?.({ payload: { awake: true, masked: false, width: 192, height: 120, data_url: `data:image/png;base64,${tag}`, captured_at_ms: at } });
      });
      const cycleVisibility = () => {
        for (const value of ["hidden", "visible"] as const) {
          Object.defineProperty(document, "visibilityState", { configurable: true, value });
          act(() => { document.dispatchEvent(new Event("visibilitychange")); });
        }
      };

      const user = userEvent.setup();
      render(<><ComputerControlBar disableConfigSync /><PluginsPage plugin="computer_use" /></>);
      await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
      await waitFor(() => expect(usePluginsStore.getState().permissions?.all_granted).toBe(true));

      const card = screen.getByTestId("bots-computer-card");
      await user.click(screen.getByRole("radio", { name: "Controlled" }));
      await waitFor(() => expect(card).toHaveAttribute("data-computer-state", "awake"));
      emitThumb("before", 1);
      expect(screen.getByTestId("bots-computer-live-img")).toHaveAttribute("src", "data:image/png;base64,before");

      await user.click(screen.getByRole("radio", { name: "Guide only (Annotate)" }));
      await waitFor(() => expect(pending.guide_only).toHaveLength(1));
      const acquiresBeforeStop = invoke.mock.calls.filter(([c]) => c === "computer_preview_acquire").length;
      if (stopPath === "button") await user.click(within(card).getByRole("button", { name: "Stop" }));
      else if (stopPath === "double-esc") { fireEvent.keyDown(window, { key: "Escape" }); fireEvent.keyDown(window, { key: "Escape" }); }
      else act(() => { listeners.get(COMPUTER_ABORTED_EVENT)?.({ payload: {} }); });
      await waitFor(() => expect(pending.off).toHaveLength(1));

      expect(card).toHaveAttribute("data-computer-state", "asleep");
      cycleVisibility();
      emitThumb("held", 2);
      expect(screen.queryByTestId("bots-computer-live-img")).toBeNull();

      await act(async () => { pending.off.shift()?.({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true }); await Promise.resolve(); });
      await act(async () => { pending.guide_only.shift()?.({ enabled: true, mode: "guide_only", pointer_pause: true, double_esc_abort: true }); await Promise.resolve(); });
      cycleVisibility();
      emitThumb("late", 3);
      expect(screen.getByRole("radio", { name: "Off" })).toBeChecked();
      expect(card).toHaveAttribute("data-computer-state", "asleep");
      expect(screen.queryByTestId("bots-computer-live-img")).toBeNull();
      expect(invoke.mock.calls.filter(([c]) => c === "computer_preview_acquire")).toHaveLength(acquiresBeforeStop);
      expect(usePluginsStore.getState().overview?.computer_use).toEqual({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true });
      expect(usePluginsStore.getState().grants).toHaveLength(1);
      expect(usePluginsStore.getState().permissions?.all_granted).toBe(true);

      await user.click(within(card).getByRole("button", { name: "Wake computer" }));
      await waitFor(() => expect(card).toHaveAttribute("data-computer-state", "awake"));
      expect(screen.getByRole("radio", { name: "Controlled" })).toBeChecked();
      expect(invoke.mock.calls.filter(([c]) => c === "computer_preview_acquire").length).toBeGreaterThan(acquiresBeforeStop);
    },
  );
});
