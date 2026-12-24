// @vitest-environment node
import { describe, expect, it } from "vitest";
import { chooseSide, matchSelectedModelId, placeFloating } from "./ModelPicker";
import type { ModelInfo } from "../../../../api/types";

describe("picker placement", () => {
  const anchor = { left: 800, right: 880, top: 400, bottom: 428 } as DOMRect;
  const size = { width: 362, height: 249 };

  it("opens below when it fits, keeping inside the window", () => {
    expect(placeFloating(anchor, size, { width: 1000, height: 900 })).toMatchObject({ left: 632, top: 432 });
  });

  it("flips above, then beside when neither fits", () => {
    expect(placeFloating(anchor, size, { width: 1400, height: 600 })).toMatchObject({ left: 800, top: 147 });
    const short = { ...anchor, top: 284, bottom: 312 } as DOMRect;
    expect(placeFloating(short, { width: 362, height: 340 }, { width: 1051, height: 534 }).left).toBe(434);
  });

  it("anchors above the composer + trigger without detaching over the sidebar", () => {
    const composerPlus = { left: 398, right: 430, top: 748, bottom: 780 } as DOMRect;
    const pickerSize = { width: 380, height: 420 };
    const viewport = { width: 1280, height: 800 };
    expect(chooseSide(composerPlus, pickerSize.height, viewport)).toBe("above");
    expect(placeFloating(composerPlus, pickerSize, viewport, "above")).toMatchObject({ left: 398, top: 324 });
    // Even if forced beside near the left edge, never detach to left: 6px over the sidebar when anchor.left fits.
    const nearLeft = { left: 260, right: 292, top: 300, bottom: 332 } as DOMRect;
    expect(placeFloating(nearLeft, { width: 380, height: 420 }, { width: 1280, height: 500 }, "beside").left).toBe(260);
  });

  it("stays on the side it opened on when the content changes height", () => {
    const short = { ...anchor, top: 284, bottom: 312 } as DOMRect;
    const window = { width: 1051, height: 534 };
    const side = chooseSide(short, 348, window);
    expect(side).toBe("beside");
    const tall = placeFloating(short, { width: 362, height: 348 }, window, side);
    const small = placeFloating(short, { width: 362, height: 120 }, window, side);
    expect(small.left).toBe(tall.left);
  });
});

describe("matchSelectedModelId", () => {
  const model = (id: string, label: string, is_default = false): ModelInfo => ({
    id, label, description: null, is_default, custom: false, options: [],
  });
  const catalog = [
    model("sonnet", "Claude Sonnet", true),
    model("opus", "Claude Opus"),
    model("haiku", "Claude Haiku"),
  ];

  it("matches numeric/date version suffixes without matching variant tokens or versioned bases, and picks the longest valid match", () => {
    expect(matchSelectedModelId("claude-opus-5-5", catalog)).toBe("opus");
    expect(matchSelectedModelId("claude-opus-5-5", [model("claude-opus", "Claude Opus")])).toBe("claude-opus");
    expect(matchSelectedModelId("anthropic/claude-opus-5-5", catalog)).toBe("opus");
    expect(matchSelectedModelId("opus", catalog)).toBe("opus");
    expect(matchSelectedModelId(null, catalog)).toBe("sonnet");
    expect(matchSelectedModelId("saved-model", catalog)).toBeNull();
    // Never falsely match variant suffixes or bump a versioned base to a different minor version.
    expect(matchSelectedModelId("claude-sonnet-4-5", [model("claude-sonnet-4", "Claude Sonnet 4")])).toBeNull();
    expect(matchSelectedModelId("gpt-5-mini", [model("gpt-5", "GPT-5")])).toBeNull();
    // Dated suffixes match the longest valid candidate cleanly.
    expect(matchSelectedModelId("claude-sonnet-5-5-1m-20260101", [
      model("claude-sonnet", "Claude Sonnet"),
      model("sonnet-5-5-1m", "Sonnet 5.5 1M"),
    ])).toBe("sonnet-5-5-1m");
    expect(matchSelectedModelId("claude-sonnet-4-5-20260101", [
      model("claude-sonnet", "Claude Sonnet"),
      model("claude-sonnet-4-5", "Claude Sonnet 4.5"),
    ])).toBe("claude-sonnet-4-5");
  });
});
