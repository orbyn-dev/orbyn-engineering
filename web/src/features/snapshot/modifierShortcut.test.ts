import { describe, expect, it } from "vitest";
import {
  MODIFIER_SHORTCUTS_AVAILABLE,
  modifierShortcutKeys,
  modifierShortcutText,
  readModifierShortcut,
} from "./modifierShortcut";

describe("the both-Shift and modifier-pair shortcuts", () => {
  it("stay off until the shell has a key tap", () => {
    expect(MODIFIER_SHORTCUTS_AVAILABLE).toBe(false);
  });

  it("read the two contract shapes", () => {
    expect(readModifierShortcut({ kind: "both-shift-keys" })).toEqual({ kind: "both-shift-keys" });
    expect(readModifierShortcut({ kind: "modifier-pair", first: "command", second: "alt" }))
      .toEqual({ kind: "modifier-pair", first: "command", second: "alt" });
  });

  it("keep a pair in one order whichever way it was written", () => {
    expect(readModifierShortcut({ kind: "modifier-pair", first: "shift", second: "command" }))
      .toEqual({ kind: "modifier-pair", first: "command", second: "shift" });
  });

  it("refuse anything else instead of guessing", () => {
    for (const bad of [
      null,
      "both-shift-keys",
      {},
      { kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false },
      { kind: "both-shift-keys", extra: true },
      { kind: "modifier-pair", first: "shift", second: "shift" },
      { kind: "modifier-pair", first: "command" },
      { kind: "modifier-pair", first: "fn", second: "alt" },
      { kind: "modifier-pair", first: "command", second: "alt", key: "9" },
    ]) {
      expect(readModifierShortcut(bad), JSON.stringify(bad)).toBeNull();
    }
  });

  it("read as a person writes them on each platform", () => {
    const pair = { kind: "modifier-pair", first: "command", second: "alt" } as const;
    expect(modifierShortcutText(pair, "macos")).toBe("⌘⌥");
    expect(modifierShortcutText(pair, "windows")).toBe("Win+Alt");
    expect(modifierShortcutText({ kind: "both-shift-keys" }, "macos")).toBe("Both Shift keys");
    expect(modifierShortcutKeys({ kind: "both-shift-keys" }, "windows").map((key) => key.aria)).toEqual(["Left Shift", "Right Shift"]);
    expect(modifierShortcutKeys(pair, "macos").map((key) => key.aria)).toEqual(["Command", "Option"]);
  });
});
