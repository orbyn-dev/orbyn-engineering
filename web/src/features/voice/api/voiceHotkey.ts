import { DEFAULT_VOICE_HOTKEY } from "../../../product/shell/shortcutDefaults.ts";

export { DEFAULT_VOICE_HOTKEY };

const MODIFIER_TOKENS = new Set([
  "option",
  "alt",
  "cmd",
  "command",
  "meta",
  "super",
  "ctrl",
  "control",
  "shift",
  "mod",
]);

const NAMED_KEYS = new Set([
  "space",
  "esc",
  "escape",
  "enter",
  "tab",
  "backspace",
  "delete",
  "insert",
  "home",
  "end",
  "pageup",
  "pagedown",
  "arrowup",
  "arrowdown",
  "arrowleft",
  "arrowright",
]);

function isSupportedHotkeyKey(part: string): boolean {
  if (/^[a-z0-9]$/.test(part)) return true;
  if (/^f([1-9]|1[0-9]|2[0-4])$/.test(part)) return true;
  return NAMED_KEYS.has(part);
}

/** Returns a user-facing error for an invalid in-app voice shortcut, or null when valid. */
export function validateVoiceHotkey(hotkey: string): string | null {
  const trimmed = hotkey.trim();
  if (!trimmed) return "Voice shortcut must not be empty.";
  let hasModifier = false;
  let hasKey = false;
  for (const raw of trimmed.split("+")) {
    const part = raw.trim();
    if (!part) {
      return `Voice shortcut must use modifiers and one key, like ${DEFAULT_VOICE_HOTKEY}.`;
    }
    const lower = part.toLowerCase();
    if (MODIFIER_TOKENS.has(lower)) {
      hasModifier = true;
      continue;
    }
    if (isSupportedHotkeyKey(lower)) {
      if (hasKey) {
        return `Voice shortcut must have exactly one key, like ${DEFAULT_VOICE_HOTKEY}.`;
      }
      hasKey = true;
      continue;
    }
    return `Voice shortcut key '${part}' is not supported. Use a letter, number, Space, Enter, Escape, or F1-F24.`;
  }
  if (!hasKey) return `Voice shortcut must include a key, like ${DEFAULT_VOICE_HOTKEY}.`;
  if (!hasModifier) {
    return "Voice shortcut must include a modifier such as Option, Command, or Control.";
  }
  return null;
}
