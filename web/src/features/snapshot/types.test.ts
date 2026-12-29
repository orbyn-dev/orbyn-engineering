// @vitest-environment node
import { describe, expect, it } from "vitest";
import { attachmentSourceOf, fileOfTake, isSnapShotTake, isSnapShotSource, shortcutKeys, shortcutText } from "./types";
import { sourceOf, takeOf } from "./snapshotFixture.test-support";

describe("the attachment source extension", () => {
  it("validates optional local placement metadata independently of the upload source", () => {
    const selection = { x: -820, y: 40, width: 60, height: 30, toggle: true, key: "ac1234567890abcd" };
    expect(isSnapShotTake(takeOf())).toBe(true);
    expect(isSnapShotTake(takeOf({ selection }))).toBe(true);
    for (const invalid of [{ width: 0 }, { x: Infinity }, { key: "" }, { toggle: "true" }]) {
      expect(isSnapShotTake({ ...takeOf(), selection: { ...selection, ...invalid } })).toBe(false);
    }
  });

  it("reads the service's optional source defensively", () => {
    expect(isSnapShotSource(sourceOf())).toBe(true);
    expect(isSnapShotSource(undefined)).toBe(false);
    expect(isSnapShotSource({ ...sourceOf(), kind: "file" })).toBe(false);
    expect(isSnapShotSource(sourceOf({ app_name: "a".repeat(255), window_title: "a".repeat(1000) }))).toBe(true);
    // The shell and the service count characters, not UTF-16 code units.
    expect(isSnapShotSource(sourceOf({ app_name: "😀".repeat(255), window_title: "😀".repeat(1000) }))).toBe(true);
    expect(isSnapShotSource({ ...sourceOf(), app_name: "a".repeat(256) })).toBe(false);
    expect(isSnapShotSource({ ...sourceOf(), window_title: "a".repeat(1001) })).toBe(false);
    expect(isSnapShotSource({ ...sourceOf(), app_name: "😀".repeat(256) })).toBe(false);
    expect(isSnapShotSource({ ...sourceOf(), window_title: "😀".repeat(1001) })).toBe(false);
    expect(isSnapShotSource({ ...sourceOf(), accessible_text: "a".repeat(32_001) })).toBe(false);
    expect(attachmentSourceOf({ id: "a", thread_id: "t", name: "x", mime: "image/png", size: 1n, created_at: "", source: sourceOf() })).toMatchObject({ app_name: "Safari" });
    expect(attachmentSourceOf(null)).toBeNull();
  });

  it("names the default chord ⌥ Space on macOS and Alt+Space on Windows", () => {
    const chord = { kind: "chord" as const, key: " ", mod: false, shift: false, alt: true, ctrl: false };
    expect(shortcutKeys(chord, "macos").map((key) => key.label)).toEqual(["⌥", "Space"]);
    expect(shortcutKeys(chord, "windows").map((key) => key.label)).toEqual(["Alt", "Space"]);
    expect(shortcutText(chord, "macos")).toBe("⌥ Space");
    expect(shortcutText(chord, "windows")).toBe("Alt+Space");

    const custom = { kind: "chord" as const, key: "9", mod: true, shift: true, alt: false, ctrl: false };
    expect(shortcutText(custom, "macos")).toBe("⌘⇧9");
    expect(shortcutText(custom, "windows")).toBe("Ctrl+Shift+9");
  });

  it("decodes a take into a PNG File without keeping the base64", async () => {
    const file = fileOfTake(takeOf({ png_base64: "aGVsbG8=" }));
    expect(file).toBeInstanceOf(File);
    expect(file.type).toBe("image/png");
    expect(await file.text()).toBe("hello");
  });

  it("throws when take base64 payload is invalid instead of returning a 0-byte File", () => {
    expect(() => fileOfTake(takeOf({ png_base64: "%%%not-base64%%%" }))).toThrow();
  });
});
