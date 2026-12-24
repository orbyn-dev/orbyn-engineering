import { afterEach, describe, expect, it, vi } from "vitest";
import type { KeybindingRule } from "../../api/types";
import {
  DEFAULT_VOICE_HOTKEY,
  DOUBLE_ESC_WINDOW_MS,
  chordToAriaKeyShortcuts,
  commandShortcutLabel,
  formatShortcutChord,
  quickLauncherShortcutLabel,
  snapshotShortcutLabel,
} from "./shortcutLabels";
import { commandShortcut } from "./shortcuts";

const rule = (key: string, command: string, remove = false): KeybindingRule => ({
  key,
  command,
  when: null,
  remove,
});

describe("shortcutLabels", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("exports unified voice hotkey and double-Esc defaults", () => {
    expect(DEFAULT_VOICE_HOTKEY).toBe("Option+Shift+Space");
    expect(DOUBLE_ESC_WINDOW_MS).toBe(1000);
  });

  it("formats chord strings for macOS and Windows/Linux", () => {
    expect(formatShortcutChord("mod+d", true)).toBe("⌘D");
    expect(formatShortcutChord("mod+d", false)).toBe("Ctrl+D");

    expect(formatShortcutChord("mod+shift+d", true)).toBe("⌘⇧D");
    expect(formatShortcutChord("mod+shift+d", false)).toBe("Ctrl+Shift+D");

    expect(formatShortcutChord("alt+space", true)).toBe("⌥ Space");
    expect(formatShortcutChord("alt+space", false)).toBe("Alt+Space");

    expect(formatShortcutChord("Option+Shift+Space", true)).toBe("⌥⇧ Space");
    expect(formatShortcutChord("Option+Shift+Space", false)).toBe("Alt+Shift+Space");

    expect(formatShortcutChord("mod+alt+shift+b", true)).toBe("⌘⌥⇧B");
    expect(formatShortcutChord("mod+alt+shift+b", false)).toBe("Ctrl+Alt+Shift+B");

    expect(formatShortcutChord("mod+ctrl+k", true)).toBe("⌘⌃K");
    expect(formatShortcutChord("mod+ctrl+k", false)).toBe("Ctrl+K");

    expect(formatShortcutChord("mod+f12", true)).toBe("⌘F12");
    expect(formatShortcutChord("mod+f12", false)).toBe("Ctrl+F12");

    expect(formatShortcutChord("mod++", true)).toBe("⌘+");
    expect(formatShortcutChord("mod++", false)).toBe("Ctrl++");

    expect(formatShortcutChord("esc", true)).toBe("Esc");
    expect(formatShortcutChord("esc", false)).toBe("Esc");
    expect(formatShortcutChord("", true)).toBe("");
    expect(formatShortcutChord("   ", false)).toBe("");
  });

  it("uses isMacClient() by default and treats iPhone/iPad as non-macOS", () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("");
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)");
    expect(formatShortcutChord("mod+d")).toBe("⌘D");

    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(formatShortcutChord("mod+d")).toBe("Ctrl+D");

    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)");
    expect(formatShortcutChord("mod+d")).toBe("Ctrl+D");
  });

  it("resolves commandShortcutLabel from overrides, fallbacks, and returns null when unbound", () => {
    // Before rules load (null/undefined): falls back to FALLBACK_RULES.
    expect(commandShortcutLabel("diff.toggle", undefined, true)).toBe("⌘⇧D");
    expect(commandShortcutLabel("diff.toggle", null, false)).toBe("Ctrl+Shift+D");
    expect(commandShortcutLabel("composer.dictate", undefined, true)).toBe("⌘D");
    expect(commandShortcutLabel("composer.dictate", null, false)).toBe("Ctrl+D");
    expect(commandShortcutLabel("unknown.command", undefined, true)).toBeNull();

    // Custom override wins over default.
    const overridden = [
      rule("mod+d", "diff.toggle"),
      rule("mod+shift+d", "diff.toggle"),
    ];
    expect(commandShortcutLabel("diff.toggle", overridden, true)).toBe("⌘⇧D");
    expect(commandShortcutLabel("diff.toggle", overridden, false)).toBe("Ctrl+Shift+D");

    // Removed rule or absent entry in loaded rules -> unbound (null).
    expect(commandShortcutLabel("diff.toggle", [rule("mod+d", "diff.toggle", true)], true)).toBeNull();
    expect(
      commandShortcutLabel(
        "diff.toggle",
        [rule("mod+d", "diff.toggle", false), rule("mod+d", "diff.toggle", true)],
        false,
      ),
    ).toBeNull();
    expect(commandShortcutLabel("diff.toggle", [rule("mod+b", "sidebar.toggle")], true)).toBeNull();
    expect(commandShortcutLabel("diff.toggle", [], false)).toBeNull();

    // Ordered remove:true: [add(A), add(B), remove(B)] resolves A in both commandShortcut and commandShortcutLabel.
    const stacked = [rule("mod+d", "composer.dictate"), rule("mod+alt+d", "composer.dictate"), rule("mod+alt+d", "composer.dictate", true)];
    expect(commandShortcut(stacked, "composer.dictate")).toBe("mod+d");
    expect(commandShortcutLabel("composer.dictate", stacked, true)).toBe("⌘D");
  });

  it("maps chords to WAI-ARIA aria-keyshortcuts tokens per platform", () => {
    expect(chordToAriaKeyShortcuts("mod+k", true)).toBe("Meta+K");
    expect(chordToAriaKeyShortcuts("mod+k", false)).toBe("Control+K");
    expect(chordToAriaKeyShortcuts("ctrl+k", true)).toBe("Control+K");
    expect(chordToAriaKeyShortcuts("mod+ctrl+k", true)).toBe("Meta+Control+K");
    expect(chordToAriaKeyShortcuts("mod+ctrl+k", false)).toBe("Control+K");
    expect(chordToAriaKeyShortcuts("meta+shift+p", false)).toBe("Meta+Shift+P");
    expect(chordToAriaKeyShortcuts("alt+space", true)).toBe("Alt+Space");
    expect(chordToAriaKeyShortcuts("esc", false)).toBe("Escape");
    expect(chordToAriaKeyShortcuts("", true)).toBeUndefined();
  });

  it("formats quickLauncherShortcutLabel and snapshotShortcutLabel for macOS and Windows/Linux", () => {
    const defaultLauncher = { kind: "chord" as const, key: "k", mod: true, shift: true, alt: false, ctrl: false };
    expect(quickLauncherShortcutLabel(defaultLauncher, true)).toBe("⌘⇧K");
    expect(quickLauncherShortcutLabel(defaultLauncher, false)).toBe("Ctrl+Shift+K");
    expect(quickLauncherShortcutLabel(undefined, true)).toBe("⌘⇧K");
    expect(quickLauncherShortcutLabel(null, false)).toBe("Ctrl+Shift+K");
    expect(
      quickLauncherShortcutLabel({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false }, true),
    ).toBe("⌥ Space");
    expect(
      quickLauncherShortcutLabel({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false }, false),
    ).toBe("Alt+Space");

    const defaultSnapshot = { kind: "chord" as const, key: " ", mod: false, shift: false, alt: true, ctrl: false };
    expect(snapshotShortcutLabel(defaultSnapshot, true)).toBe("⌥ Space");
    expect(snapshotShortcutLabel(defaultSnapshot, false)).toBe("Alt+Space");
    expect(snapshotShortcutLabel(undefined, true)).toBe("⌥ Space");
    expect(snapshotShortcutLabel(null, false)).toBe("Alt+Space");
    expect(
      snapshotShortcutLabel({ kind: "chord", key: "s", mod: true, shift: false, alt: true, ctrl: false }, true),
    ).toBe("⌘⌥S");
    expect(
      snapshotShortcutLabel({ kind: "chord", key: "s", mod: true, shift: false, alt: true, ctrl: false }, false),
    ).toBe("Ctrl+Alt+S");
  });
});
