/**
 * Typed client for the desktop shell's quick-launcher and menubar commands.
 * Without a Tauri bridge (plain browser), `readQuickLauncherGate` returns null and desktop-only
 * quick-launcher settings stay hidden.
 */
import { bridge } from "../../api/bridge";
import {
  isQuickLauncherState,
  type LauncherEventName,
  type MenubarAction,
  type QuickLauncherSettings,
  type QuickLauncherSetupAction,
  type QuickLauncherState,
} from "./types";

export interface LauncherTransport {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>;
  listen(event: LauncherEventName | "launcher://navigate" | "launcher://new-thread", handler: (payload: unknown) => void): Promise<() => void>;
}

export interface LauncherClient {
  state(): Promise<QuickLauncherState>;
  configure(settings: QuickLauncherSettings): Promise<QuickLauncherState>;
  setup(action: QuickLauncherSetupAction): Promise<QuickLauncherState>;
  openLauncher(): Promise<void>;
  hideLauncher(): Promise<void>;
  menubarAction(action: MenubarAction): Promise<void>;
  on(event: LauncherEventName | "launcher://navigate" | "launcher://new-thread", handler: (payload: unknown) => void): Promise<() => void>;
}

export interface QuickLauncherGate {
  client: LauncherClient;
  state: QuickLauncherState;
}

const stateOf = (value: unknown): QuickLauncherState => {
  if (!isQuickLauncherState(value)) throw new Error("The shell answered a quick launcher state this page cannot read.");
  return value;
};

export function clientOf(transport: LauncherTransport): LauncherClient {
  return {
    state: async () => stateOf(await transport.invoke("quick_launcher_state")),
    configure: async (settings) => stateOf(await transport.invoke("quick_launcher_configure", settings as unknown as Record<string, unknown>)),
    setup: async (action) => stateOf(await transport.invoke("quick_launcher_setup", { action })),
    openLauncher: async () => {
      await transport.invoke("quick_launcher_open");
    },
    hideLauncher: async () => {
      await transport.invoke("quick_launcher_hide");
    },
    menubarAction: async (action) => {
      await transport.invoke("menubar_action", { action });
    },
    on: (event, handler) => transport.listen(event, handler),
  };
}

type EventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

function tauriTransport(): LauncherTransport | null {
  const internals = bridge() as EventBridge | undefined;
  const invoke = internals?.invoke;
  if (!internals || typeof invoke !== "function") return null;
  const unregister = (id: number) => { try { internals.unregisterCallback?.(id); } catch { /* ignore */ } };
  return {
    invoke: async (command, args) => invoke.call(internals, command, args),
    listen: async (event, handler) => {
      const transform = internals.transformCallback;
      if (typeof transform !== "function") return () => undefined;
      let disposed = false;
      const callbackId = transform.call(internals, (message) => {
        if (disposed) return;
        handler(typeof message === "object" && message !== null && "payload" in message ? (message as { payload: unknown }).payload : message);
      });
      let rawEventId: unknown;
      try {
        rawEventId = await invoke.call(internals, "plugin:event|listen", { event, target: { kind: "Any" }, handler: callbackId });
      } catch (err) {
        unregister(callbackId);
        throw err;
      }
      const eventId = typeof rawEventId === "number" ? rawEventId : callbackId;
      return () => {
        if (disposed) return;
        disposed = true;
        let call: unknown;
        try { call = invoke.call(internals, "plugin:event|unlisten", { event, eventId }); } catch { call = undefined; }
        void Promise.resolve(call).catch(() => undefined).finally(() => unregister(callbackId));
      };
    },
  };
}

let installed: LauncherTransport | null | undefined;

export function installLauncherTransport(transport: LauncherTransport | null): void {
  installed = transport;
}

export function launcherTransport(): LauncherTransport | null {
  return installed === undefined ? tauriTransport() : installed;
}

export async function readQuickLauncherGate(): Promise<QuickLauncherGate | null> {
  const transport = launcherTransport();
  if (!transport) return null;
  try {
    const state = stateOf(await transport.invoke("quick_launcher_state"));
    return state.supported ? { client: clientOf(transport), state } : null;
  } catch {
    return null;
  }
}

export function resetLauncherShellForTests(): void {
  installed = undefined;
}
