/**
 * The both-Shift and modifier-pair shortcut kinds (K49, docs/snapshots.md): the wire shape and the plain rules the shell's
 * detector shares. The settings group still shows both as the disabled "Planned" choices, because the shell has no native key
 * tap yet; flip `MODIFIER_SHORTCUTS_AVAILABLE` only when it does and the designer has drawn the enabled state.
 */
import type { SnapShotPlatform } from "./types";

export const MODIFIER_SHORTCUTS_AVAILABLE = false;

export type SnapShotModifier = "command" | "control" | "alt" | "shift";

/** The fixed order a pair is kept in, so `{a, b}` and `{b, a}` are one gesture. Matches the shell's. */
const MODIFIER_ORDER: readonly SnapShotModifier[] = ["command", "control", "alt", "shift"];

export type SnapShotModifierShortcut =
  | { kind: "both-shift-keys" }
  | { kind: "modifier-pair"; first: SnapShotModifier; second: SnapShotModifier };

const isModifier = (value: unknown): value is SnapShotModifier =>
  typeof value === "string" && (MODIFIER_ORDER as readonly string[]).includes(value);

/**
 * Reads a saved or sent value defensively: only the two contract shapes, with nothing extra, and a pair of two different
 * modifiers in the fixed order. Anything else is no gesture (null), so a damaged setting falls back to the default chord.
 */
export function readModifierShortcut(value: unknown): SnapShotModifierShortcut | null {
  if (typeof value !== "object" || value === null) return null;
  const shortcut = value as Record<string, unknown>;
  const keys = Object.keys(shortcut).sort().join(",");
  if (shortcut.kind === "both-shift-keys") return keys === "kind" ? { kind: "both-shift-keys" } : null;
  if (shortcut.kind !== "modifier-pair" || keys !== "first,kind,second") return null;
  const { first, second } = shortcut;
  if (!isModifier(first) || !isModifier(second) || first === second) return null;
  const [low, high] = MODIFIER_ORDER.indexOf(first) < MODIFIER_ORDER.indexOf(second) ? [first, second] : [second, first];
  return { kind: "modifier-pair", first: low, second: high };
}

const MODIFIER_LABELS: Record<SnapShotPlatform, Record<SnapShotModifier, { label: string; aria: string }>> = {
  macos: {
    command: { label: "⌘", aria: "Command" },
    control: { label: "⌃", aria: "Control" },
    alt: { label: "⌥", aria: "Option" },
    shift: { label: "⇧", aria: "Shift" },
  },
  windows: {
    command: { label: "Win", aria: "Windows" },
    control: { label: "Ctrl", aria: "Control" },
    alt: { label: "Alt", aria: "Alt" },
    shift: { label: "Shift", aria: "Shift" },
  },
};

/** The keys as the person's keyboard names them, for the row's key caps. Both Shift keys is one cap per key. */
export function modifierShortcutKeys(shortcut: SnapShotModifierShortcut, platform: SnapShotPlatform): { label: string; aria: string }[] {
  const names = MODIFIER_LABELS[platform];
  if (shortcut.kind === "both-shift-keys") return [{ ...names.shift, aria: "Left Shift" }, { ...names.shift, aria: "Right Shift" }];
  return [names[shortcut.first], names[shortcut.second]];
}

/** The gesture in one line, for a toast, a tooltip or "Another app uses ...". */
export function modifierShortcutText(shortcut: SnapShotModifierShortcut, platform: SnapShotPlatform): string {
  if (shortcut.kind === "both-shift-keys") return "Both Shift keys";
  return modifierShortcutKeys(shortcut, platform).map((key) => key.label).join(platform === "macos" ? "" : "+");
}
