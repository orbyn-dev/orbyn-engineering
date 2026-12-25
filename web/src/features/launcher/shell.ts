/**
 * Typed client for the desktop shell's quick-launcher and menubar commands.
 * Without a Tauri bridge (plain browser), `readQuickLauncherGate` returns null and desktop-only
 * quick-launcher settings stay hidden.
 */
import { createBridgeEventTransport } from "../../api/bridge";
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
    configure: async (settings) => stateOf(await transport.invoke("quick_launcher_configure", { ...settings })),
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

let installed: LauncherTransport | null | undefined;

export function installLauncherTransport(transport: LauncherTransport | null): void {
  installed = transport;
}

export function launcherTransport(): LauncherTransport | null {
  return installed === undefined ? createBridgeEventTransport() : installed;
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
