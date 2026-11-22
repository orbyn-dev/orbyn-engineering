import { bridge } from "./bridge";
export type WindowChromeState = { supported: boolean; enabled: boolean; maximized: boolean; fullscreen: boolean; generation: string };
export type ChromeRequest = { action: "status" | "minimize" | "toggle_maximize" | "close" | "drag" | "reset_drag" | "system_menu" } | { action: "ready" | "release"; generation: string } | { action: "app_menu"; x: number; y: number };
export function parseWindowChrome(value: unknown): WindowChromeState {
  if (!value || typeof value !== "object") throw new Error("invalid_state");
  const state = value as Record<string, unknown>;
  if (!["supported", "enabled", "maximized", "fullscreen"].every(key => typeof state[key] === "boolean")) throw new Error("invalid_state");
  if (typeof state.generation !== "string" || !/^(0|[1-9][0-9]{0,19})$/.test(state.generation) || BigInt(state.generation) > 18446744073709551615n) throw new Error("invalid_state");
  return { generation: state.generation, supported: state.supported as boolean, enabled: state.enabled as boolean, maximized: state.maximized as boolean, fullscreen: state.fullscreen as boolean };
}
export async function windowChromeAction(request: ChromeRequest): Promise<WindowChromeState> {
  const native = bridge();
  if (typeof native?.invoke !== "function") throw new Error("unavailable");
  if (request.action === "app_menu" && (!Number.isFinite(request.x) || !Number.isFinite(request.y) || request.x < 0 || request.y < 0)) throw new Error("invalid_anchor");
  return parseWindowChrome(await native.invoke("window_chrome", { request }));
}
export async function readWindowChrome(): Promise<WindowChromeState | null> {
  if (typeof bridge()?.invoke !== "function") return null;
  const state = await windowChromeAction({ action: "status" });
  return state.supported ? state : null;
}
