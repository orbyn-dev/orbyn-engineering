import { afterEach, describe, expect, it, vi } from "vitest";
import { OVERLAY_STATE_COMMAND, fetchOverlayState, listenOverlayEvent, subscribeDesktopOverlay } from "./overlayBridge";
import { OVERLAY_COMMAND_EVENT, OVERLAY_MODE_EVENT } from "./overlayModel";

const clearBridge = () => { delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__; };
const flush = async () => { for (let i = 0; i < 6; i += 1) await Promise.resolve(); };
const installBridge = (invoke: (cmd: string, args?: Record<string, unknown>) => unknown) => {
  const cbs = new Map<number, (e: unknown) => void>();
  let nextId = 1;
  const unregisterCallback = vi.fn((id: number) => { cbs.delete(id); });
  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
    invoke,
    transformCallback: (cb: (e: unknown) => void) => { const id = nextId++; cbs.set(id, cb); return id; },
    unregisterCallback,
  };
  return { cbs, unregisterCallback };
};

describe("overlayBridge Tauri v2 event target & unmount cleanup", () => {
  afterEach(() => { clearBridge(); vi.restoreAllMocks(); });

  it("passes target { kind: 'Any' }, unregisters/unlistens once, handles pending-unmount/reject/throw, and routes subscribe/fetch", async () => {
    const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => (cmd === "plugin:event|listen" ? 77 : args));
    const { cbs, unregisterCallback } = installBridge(invoke);
    const received: unknown[] = [];
    const unlisten = listenOverlayEvent(OVERLAY_COMMAND_EVENT, (p) => received.push(p));
    await flush();
    expect(invoke).toHaveBeenCalledWith("plugin:event|listen", { event: OVERLAY_COMMAND_EVENT, target: { kind: "Any" }, handler: 1 });
    cbs.get(1)?.({ payload: { kind: "clear" } });
    expect(received).toEqual([{ kind: "clear" }]);
    unlisten(); unlisten(); await flush();
    expect(unregisterCallback).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", { event: OVERLAY_COMMAND_EVENT, eventId: 77 });
    expect(invoke.mock.calls.filter(([c]) => c === "plugin:event|unlisten")).toHaveLength(1);

    let resolveListen!: (eventId: number) => void;
    const invokePending = vi.fn((cmd: string) => cmd === "plugin:event|listen" ? new Promise<number>((r) => { resolveListen = r; }) : Promise.resolve());
    const pending = installBridge(invokePending);
    const handler = vi.fn();
    const stop = listenOverlayEvent(OVERLAY_COMMAND_EVENT, handler);
    await flush(); stop();
    expect(pending.unregisterCallback).toHaveBeenCalledTimes(1); expect(pending.cbs.size).toBe(0);
    resolveListen(404); await flush();
    expect(invokePending).toHaveBeenCalledWith("plugin:event|unlisten", { event: OVERLAY_COMMAND_EVENT, eventId: 404 });
    expect(handler).not.toHaveBeenCalled();

    const rej = installBridge(vi.fn(() => Promise.reject(new Error("denied"))));
    listenOverlayEvent(OVERLAY_MODE_EVENT, vi.fn()); await flush();
    expect(rej.unregisterCallback).toHaveBeenCalledTimes(1);

    const syncThrow = installBridge(vi.fn(() => { throw new Error("sync boom"); }));
    expect(() => listenOverlayEvent(OVERLAY_MODE_EVENT, vi.fn())).not.toThrow(); await flush();
    expect(syncThrow.unregisterCallback).toHaveBeenCalledTimes(1);

    let eid = 100;
    const routed = installBridge(vi.fn(async (cmd: string) =>
      cmd === "plugin:event|listen" ? ++eid : cmd === OVERLAY_STATE_COMMAND ? { mode: "guide_only", visible: true, active_commands: [{ kind: "clear" }] } : undefined));
    const onCommand = vi.fn(), onMode = vi.fn();
    const unsub = subscribeDesktopOverlay({ onCommand, onMode }); await flush();
    routed.cbs.get(1)?.({ payload: { mode: "controlled", command: { kind: "pre_click_ripple", x: 10, y: 20 } } });
    routed.cbs.get(2)?.({ payload: { mode: "guide_only" } });
    expect(onMode).toHaveBeenNthCalledWith(1, "controlled"); expect(onMode).toHaveBeenNthCalledWith(2, "guide_only");
    expect(onCommand).toHaveBeenCalledWith({ kind: "pre_click_ripple", x: 10, y: 20, mode: undefined });
    expect(await fetchOverlayState()).toEqual({ mode: "guide_only", commands: [{ kind: "clear", mode: undefined }] });
    unsub();
  });
});
