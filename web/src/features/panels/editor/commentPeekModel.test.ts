import { describe, expect, it } from "vitest";
import { PEEK_GUTTER, peekBox, peekPlacement } from "./commentPeekModel";

describe("peekPlacement", () => {
  it("puts the card under the line when it fits below", () => {
    expect(peekPlacement({ lineTop: 40, lineHeight: 19, cardHeight: 100, bodyHeight: 300 })).toEqual({ top: 59, above: false });
  });

  it("flips above the line when below has less room than the card needs", () => {
    expect(peekPlacement({ lineTop: 200, lineHeight: 19, cardHeight: 100, bodyHeight: 250 })).toEqual({ top: 100, above: true });
  });

  it("keeps the card below when it exactly fills the room under the line", () => {
    expect(peekPlacement({ lineTop: 100, lineHeight: 19, cardHeight: 81, bodyHeight: 200 })).toEqual({ top: 119, above: false });
  });

  it("flips at one pixel past the exact fit", () => {
    expect(peekPlacement({ lineTop: 100, lineHeight: 19, cardHeight: 82, bodyHeight: 200 })).toEqual({ top: 18, above: true });
  });
});

describe("peekBox", () => {
  it("starts at the code's edge and is at most 420 px wide", () => {
    expect(peekBox({ bodyWidth: 900, gutterWidth: PEEK_GUTTER })).toEqual({ left: 44, width: 420, narrow: false });
  });

  it("keeps the code edge at the exact wide boundary", () => {
    expect(peekBox({ bodyWidth: 488, gutterWidth: PEEK_GUTTER })).toEqual({ left: 44, width: 420, narrow: false });
  });

  it("takes both 16 px margins when the body is too narrow for a 420 px card", () => {
    expect(peekBox({ bodyWidth: 487, gutterWidth: PEEK_GUTTER })).toEqual({ left: 16, width: 455, narrow: true });
    expect(peekBox({ bodyWidth: 320, gutterWidth: PEEK_GUTTER })).toEqual({ left: 16, width: 288, narrow: true });
  });
});
