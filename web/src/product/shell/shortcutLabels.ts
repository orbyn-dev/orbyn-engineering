import type { KeybindingRule } from "../../api/types";
import { isMacClient } from "../../lib/platform";
import type { SnapShotShortcutPref } from "../state/ui/types";
import { DEFAULT_VOICE_HOTKEY, DOUBLE_ESC_WINDOW_MS } from "./shortcutDefaults";
import { FALLBACK_RULES } from "./shortcuts";

export { DEFAULT_VOICE_HOTKEY, DOUBLE_ESC_WINDOW_MS };

const DEFAULT_QUICK_LAUNCHER_CHORD = "alt+space";
const DEFAULT_SNAPSHOT_CHORD = "mod+shift+9";

const KEY_LABELS: Record<string, string> = {
  space: "Space",
  esc: "Esc",
  escape: "Esc",
  enter: "Enter",
  return: "Enter",
  tab: "Tab",
  backspace: "Backspace",
  delete: "Delete",
  insert: "Insert",
  home: "Home",
  end: "End",
  pageup: "PageUp",
  pagedown: "PageDown",
  up: "↑",
  down: "↓",
  left: "←",
  right: "→",
  arrowup: "↑",
  arrowdown: "↓",
  arrowleft: "←",
  arrowright: "→",
};

function formatKeyToken(raw: string): string {
  if (raw === " ") return "Space";
  const key = raw.trim().toLowerCase();
  if (!key) return "";
  if (KEY_LABELS[key]) return KEY_LABELS[key];
  if (/^f([1-9]|1[0-9]|2[0-4])$/.test(key)) return key.toUpperCase();
  return key.length === 1 ? key.toUpperCase() : key.charAt(0).toUpperCase() + key.slice(1);
}

/**
 * Formats a shortcut chord string (`mod+d`, `mod+shift+d`, `alt+space`, `Option+Shift+Space`)
 * for macOS (`⌘D`, `⌘⇧D`, `⌥ Space`) or Windows/Linux (`Ctrl+D`, `Ctrl+Shift+D`, `Alt+Space`).
 */
export function formatShortcutChord(chord: string, isMac: boolean = isMacClient()): string {
  if (!chord || (chord !== " " && !chord.trim())) return "";
  const rawParts = chord === " " ? [" "] : chord.split(/\+(?=.)/);
  const rawKey = rawParts.pop() ?? "";
  const label = formatKeyToken(rawKey);
  if (!label) return "";

  const modTokens = new Set(rawParts.map((part) => part.trim().toLowerCase()).filter(Boolean));
  const modifiers: string[] = [];
  const add = (token: string) => {
    if (!modifiers.includes(token)) modifiers.push(token);
  };

  if (modTokens.has("mod")) add(isMac ? "⌘" : "Ctrl");
  if (modTokens.has("ctrl") || modTokens.has("control")) add(isMac ? "⌃" : "Ctrl");
  if (modTokens.has("meta") || modTokens.has("cmd") || modTokens.has("command") || modTokens.has("super")) {
    add(isMac ? "⌘" : "Meta");
  }
  if (modTokens.has("alt") || modTokens.has("option")) add(isMac ? "⌥" : "Alt");
  if (modTokens.has("shift")) add(isMac ? "⇧" : "Shift");

  if (!isMac) return [...modifiers, label].join("+");
  if (modifiers.length === 0) return label;
  const joinedMods = modifiers.join("");
  return label === "Space" ? `${joinedMods} ${label}` : `${joinedMods}${label}`;
}

function resolveCommandChord(
  commandId: string,
  rules?: readonly KeybindingRule[] | null,
): string | null {
  const source = rules ?? FALLBACK_RULES;
  const active: string[] = [];
  for (const rule of source) {
    if (rule.command !== commandId) continue;
    const key = rule.key.trim();
    if (!key) continue;
    if (rule.remove) {
      const normalized = key.toLowerCase();
      for (let i = active.length - 1; i >= 0; i -= 1) {
        if (active[i]!.toLowerCase() === normalized) active.splice(i, 1);
      }
    } else {
      active.push(key);
    }
  }
  return active.at(-1) ?? null;
}

/**
 * Formats the active shortcut label for a command from loaded keybinding rules (or `FALLBACK_RULES`
 * before rules load). Returns `null` when the command is unbound or removed.
 */
export function commandShortcutLabel(
  commandId: string,
  rules?: readonly KeybindingRule[] | null,
  isMac: boolean = isMacClient(),
): string | null {
  const chord = resolveCommandChord(commandId, rules);
  if (!chord) return null;
  const formatted = formatShortcutChord(chord, isMac);
  return formatted || null;
}

function chordPrefToString(shortcut: SnapShotShortcutPref): string {
  const parts: string[] = [];
  if (shortcut.mod) parts.push("mod");
  if (shortcut.ctrl) parts.push("ctrl");
  if (shortcut.alt) parts.push("alt");
  if (shortcut.shift) parts.push("shift");
  const key = shortcut.key === " " ? "space" : shortcut.key.trim();
  if (!key) return "";
  parts.push(key);
  return parts.join("+");
}

function formatChordPrefOrDefault(
  shortcut: SnapShotShortcutPref | string | null | undefined,
  fallbackChord: string,
  isMac: boolean,
): string {
  const chord = typeof shortcut === "string"
    ? shortcut.trim()
    : shortcut
      ? chordPrefToString(shortcut)
      : "";
  return formatShortcutChord(chord || fallbackChord, isMac);
}

/** Formats the configured Quick Launcher shortcut (`⌥ Space` on macOS, `Alt+Space` elsewhere by default). */
export function quickLauncherShortcutLabel(
  shortcut?: SnapShotShortcutPref | string | null,
  isMac: boolean = isMacClient(),
): string {
  return formatChordPrefOrDefault(shortcut, DEFAULT_QUICK_LAUNCHER_CHORD, isMac);
}

/** Formats the configured Snap Shot shortcut (`⌘⇧9` on macOS, `Ctrl+Shift+9` elsewhere by default). */
export function snapshotShortcutLabel(
  shortcut?: SnapShotShortcutPref | string | null,
  isMac: boolean = isMacClient(),
): string {
  return formatChordPrefOrDefault(shortcut, DEFAULT_SNAPSHOT_CHORD, isMac);
}
