/**
 * Contracts and formatting helpers for the menu-bar popover and quick launcher (Pass 514).
 */
import type { SnapShotShortcutPref } from "../../product/state/ui/types";

export type LauncherPlatform = "macos" | "windows";
export type LauncherChord = SnapShotShortcutPref;

export interface QuickLauncherSettings {
  quick_launcher_shortcut: LauncherChord;
}

export interface QuickLauncherState {
  supported: boolean;
  platform: LauncherPlatform;
  shortcut: LauncherChord;
  shortcut_registered: boolean;
  shortcut_message: string | null;
}

export type QuickLauncherSetupAction = "retry_shortcut";

export type LauncherEventName = "quick_launcher://state_changed" | "quick_launcher://opened" | "menubar://opened";

export type MenubarAction =
  | { type: "focus_thread"; thread_id: string }
  | { type: "open_orbyn" }
  | { type: "open_quick_launcher" }
  | { type: "point_and_chat" }
  | { type: "open_settings_quick_launcher" }
  | { type: "new_thread"; project_id: string | null; draft: string | null }
  | { type: "quit" };

export const DEFAULT_QUICK_LAUNCHER_SHORTCUT: LauncherChord = {
  kind: "chord",
  key: "k",
  mod: true,
  shift: true,
  alt: false,
  ctrl: false,
};

export interface ShortcutKeyCap {
  label: string;
  aria: string;
}

const displayKey = (key: string): string => {
  if (key === " " || key.toLowerCase() === "space") return "Space";
  return key.length === 1 ? key.toUpperCase() : key;
};

/** Key caps for the quick launcher shortcut on macOS (`⌘⇧K`) and Windows (`Ctrl+Shift+K`). */
export function quickLauncherShortcutKeys(shortcut: LauncherChord, platform: LauncherPlatform): ShortcutKeyCap[] {
  const keys: ShortcutKeyCap[] = [];
  if (shortcut.mod) keys.push(platform === "macos" ? { label: "⌘", aria: "Command" } : { label: "Ctrl", aria: "Control" });
  if (shortcut.ctrl && !(platform === "windows" && shortcut.mod)) {
    keys.push(platform === "macos" ? { label: "⌃", aria: "Control" } : { label: "Ctrl", aria: "Control" });
  }
  if (shortcut.alt) keys.push(platform === "macos" ? { label: "⌥", aria: "Option" } : { label: "Alt", aria: "Alt" });
  if (shortcut.shift) keys.push(platform === "macos" ? { label: "⇧", aria: "Shift" } : { label: "Shift", aria: "Shift" });
  const key = displayKey(shortcut.key);
  keys.push({ label: key, aria: key });
  return keys;
}

/** Single-line shortcut text (`⌘⇧K` on macOS, `Ctrl+Shift+K` on Windows by default). */
export function quickLauncherShortcutText(shortcut: LauncherChord, platform: LauncherPlatform): string {
  const caps = quickLauncherShortcutKeys(shortcut, platform);
  if (platform !== "macos") return caps.map((cap) => cap.label).join("+");
  const last = caps.at(-1)?.label ?? "";
  const mods = caps.slice(0, -1).map((cap) => cap.label).join("");
  if (!mods) return last;
  return last === "Space" ? `${mods} ${last}` : `${mods}${last}`;
}

/** Inline amber error text for Settings › General › Quick launcher when global registration fails. */
export const QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY =
  "That shortcut could not be registered. Another app may be using it. Choose another key, or open the launcher from the menu bar.";

export function quickLauncherConflictLead(shortcut: LauncherChord, platform: LauncherPlatform): string {
  return `Global shortcut ${quickLauncherShortcutText(shortcut, platform)} is held by another app — choose a new key in `;
}

export function quickLauncherConflictText(shortcut: LauncherChord, platform: LauncherPlatform): string {
  return `${quickLauncherConflictLead(shortcut, platform)}Settings.`;
}

export function isQuickLauncherState(value: unknown): value is QuickLauncherState {
  if (typeof value !== "object" || value === null) return false;
  const state = value as Record<string, unknown>;
  const shortcut = state.shortcut as Record<string, unknown> | undefined;
  return typeof state.supported === "boolean"
    && (state.platform === "macos" || state.platform === "windows")
    && typeof state.shortcut_registered === "boolean"
    && (state.shortcut_message === null || typeof state.shortcut_message === "string")
    && typeof shortcut === "object" && shortcut !== null
    && shortcut.kind === "chord"
    && typeof shortcut.key === "string";
}
