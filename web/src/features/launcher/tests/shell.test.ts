import { afterEach, describe, expect, it, vi } from "vitest";
import { launcherTransport, resetLauncherShellForTests } from "../shell";

function installTauriBridge(opts?: { listenResult?: unknown; listenError?: Error; unlistenError?: Error }) {
  const callbacks = new Map<number, (event: unknown) => void>();
  let nextId = 20;
  const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
    if (command === "plugin:event|listen") { if (opts?.listenError) throw opts.listenError; return "listenResult" in (opts ?? {}) ? opts!.listenResult : 777; }
    if (command === "plugin:event|unlisten") { if (opts?.unlistenError) throw opts.unlistenError; return null; }
    return args;
  });
  const transformCallback = vi.fn((callback: (event: unknown) => void) => { const id = ++nextId; callbacks.set(id, callback); return id; });
  const unregisterCallback = vi.fn((id: number) => { callbacks.delete(id); });
  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke, transformCallback, unregisterCallback };
  resetLauncherShellForTests();
  return { invoke, unregisterCallback, callbacks };
}

afterEach(() => { resetLauncherShellForTests(); delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__; vi.restoreAllMocks(); });

describe("launcher Tauri v2 event bridge", () => {
  it("passes target Any, unwraps payloads, passes returned eventId to unlisten, and cleans up idempotently", async () => {
    const { invoke, unregisterCallback, callbacks } = installTauriBridge({ listenResult: 808 });
    const received: unknown[] = [];
    const stop = await launcherTransport()!.listen("launcher://navigate", (payload) => received.push(payload));
    expect(invoke).toHaveBeenCalledWith("plugin:event|listen", { event: "launcher://navigate", target: { kind: "Any" }, handler: 21 });
    const cb = callbacks.get(21)!;
    cb({ event: "launcher://navigate", id: 808, payload: { href: "#/settings" } });
    cb({ raw: true });
    expect(received).toEqual([{ href: "#/settings" }, { raw: true }]);
    stop();
    stop();
    await vi.waitFor(() => expect(unregisterCallback).toHaveBeenCalledTimes(1));
    expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", { event: "launcher://navigate", eventId: 808 });
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "plugin:event|unlisten")).toHaveLength(1);
    expect(unregisterCallback).toHaveBeenCalledWith(21);
    cb({ payload: { href: "#/late" } });
    expect(received).toEqual([{ href: "#/settings" }, { raw: true }]);
  });

  it("falls back to callbackId when listen returns a non-number and still unregisters if unlisten rejects", async () => {
    const { invoke, unregisterCallback } = installTauriBridge({ listenResult: null, unlistenError: new Error("unlisten failed") });
    const stop = await launcherTransport()!.listen("launcher://new-thread", vi.fn());
    stop();
    await vi.waitFor(() => expect(unregisterCallback).toHaveBeenCalledWith(21));
    expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", { event: "launcher://new-thread", eventId: 21 });
  });

  it("unregisters callback and rethrows when plugin:event|listen rejects", async () => {
    const { unregisterCallback } = installTauriBridge({ listenError: new Error("invalid target") });
    await expect(launcherTransport()!.listen("quick_launcher://state_changed", vi.fn())).rejects.toThrow("invalid target");
    expect(unregisterCallback).toHaveBeenCalledTimes(1);
    expect(unregisterCallback).toHaveBeenCalledWith(21);
  });
});
