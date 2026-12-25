import { describe, expect, it } from "vitest";
import { computeConflictDiff, MAX_LINE_DISPLAY_CHARS } from "../tools/sourceControl/conflictDiff";
import {
  LARGE_DIFF_BYTES,
  LARGE_DIFF_LINES,
  measurePatch,
  previewSlice,
} from "../tools/sourceControl/diffViewerHelpers";

describe("IDE diff size limits", () => {
  it("counts UTF-8 bytes even when a short patch crosses 512 KiB", () => {
    const exact = "😀".repeat(LARGE_DIFF_BYTES / 4);
    expect(measurePatch(exact).bytes).toBe(LARGE_DIFF_BYTES);
    expect(measurePatch(exact + "x")).toEqual({
      bytes: LARGE_DIFF_BYTES + 1, lines: 1, exceedsLines: false,
    });
  });

  it("counts the full patch even after reaching the line limit", () => {
    const patch = "\n".repeat(LARGE_DIFF_LINES) + "é中😀";
    expect(measurePatch(patch)).toEqual({
      bytes: LARGE_DIFF_LINES + 9, lines: LARGE_DIFF_LINES + 1, exceedsLines: true,
    });
    expect(previewSlice(patch)).toBe("\n".repeat(1499));
  });

  it("keeps complete code points up to the 128 KiB preview boundary", () => {
    const prefix = "x".repeat(128 * 1024 - 4);
    expect(previewSlice(prefix + "😀!").slice(prefix.length)).toBe("😀");
    expect(previewSlice(prefix + "中😀").slice(prefix.length)).toBe("中");
    expect(previewSlice(prefix + "abc😀").slice(prefix.length)).toBe("abc");
    expect(measurePatch(prefix + "中😀").bytes).toBe(prefix.length + 7);
  });
});

describe("save conflict byte limits", () => {
  it("counts UTF-8 and preserves a complete emoji exactly at the preview boundary", () => {
    const exact = computeConflictDiff("é😀", "é😀", { maxBytes: 6 });
    expect(exact).toMatchObject({ truncated: false, draftBytes: 6, diskBytes: 6 });
    const clipped = computeConflictDiff("é😀x", "é😀y", { maxBytes: 6 });
    expect(clipped).toMatchObject({ truncated: true, differsBeyondPreview: true, draftBytes: 7, diskBytes: 7 });
    expect(clipped.rows[0]?.draftText).toBe("é😀");
  });

  it("keeps the display clamp on a code point boundary", () => {
    const prefix = "a".repeat(MAX_LINE_DISPLAY_CHARS - 1);
    const diff = computeConflictDiff(prefix + "😀", prefix + "🚀");
    expect(diff.rows[0]?.draftText).toBe(prefix + "😀");
    expect(diff.rows[0]?.differsBeyondClamp).toBeUndefined();
    const longer = computeConflictDiff(prefix + "😀xx", prefix + "😀yy");
    expect(longer.rows[0]?.draftText).toBe(prefix + "😀… (+2 chars)");
    expect(longer.rows[0]?.differsBeyondClamp).toBe(true);
  });

  it("omits partial code points instead of splitting a surrogate pair", () => {
    const clipped = computeConflictDiff("ab😀", "ab中", { maxBytes: 3 });
    expect(clipped.truncated).toBe(true);
    expect(clipped.rows[0]).toMatchObject({ draftText: "ab", diskText: "ab", kind: "equal" });
    expect(clipped.differsBeyondPreview).toBe(true);
  });
});
