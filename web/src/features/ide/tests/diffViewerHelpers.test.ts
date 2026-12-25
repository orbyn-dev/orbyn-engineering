import { describe, expect, it } from "vitest";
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
