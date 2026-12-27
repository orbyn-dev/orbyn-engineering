/** Shared by the line numbers and comment indicators in the read-only viewer. */
export const PEEK_GUTTER = 44;
/** A card is never wider than this beside the code. */
export const PEEK_MAX_WIDTH = 420;
/** Space kept between the card and the editor's right edge. */
export const PEEK_SIDE = 24;
/** A narrow card keeps this much of the editor body on either side. */
export const PEEK_EDGE = 16;

export interface PeekPlacement {
  /** The card's top inside the editor body, after the text's scroll; never above the body. */
  top: number;
  /** Below did not fit, so the card sits above the line, its bottom at the line's top. */
  above: boolean;
  /** The body's height when it is finite, so a card taller than the body can be capped. */
  maxHeight: number | undefined;
}

/**
 * Where a card goes beside its line, in the editor body's coordinates. Below the line is the
 * default; a card that would end past the body flips to above the line and is anchored by its
 * bottom edge to the line's top. An exact fit stays below. A card that fits neither is pushed
 * inside the body and capped to its height.
 */
export function peekPlacement({
  lineTop,
  lineHeight,
  cardHeight,
  bodyHeight,
}: {
  lineTop: number;
  lineHeight: number;
  cardHeight: number;
  bodyHeight: number;
}): PeekPlacement {
  const below = lineTop + lineHeight;
  const above = cardHeight > bodyHeight - below;
  const top = above ? lineTop - cardHeight : below;
  const maxTop = Math.max(0, bodyHeight - cardHeight);
  return {
    top: Math.min(Math.max(top, 0), maxTop),
    above,
    maxHeight: Number.isFinite(bodyHeight) ? bodyHeight : undefined,
  };
}

export interface PeekBox {
  left: number;
  width: number;
  narrow: boolean;
}

/**
 * The card starts at the code's left edge (right of the gutter) and is at most 420 px wide. A body
 * too narrow for 420 px, the gutter and 24 px of space gives the card the body's two 16 px margins.
 */
export function peekBox({ bodyWidth, gutterWidth }: { bodyWidth: number; gutterWidth: number }): PeekBox {
  if (bodyWidth < PEEK_MAX_WIDTH + gutterWidth + PEEK_SIDE) {
    return { left: PEEK_EDGE, width: Math.max(0, bodyWidth - PEEK_EDGE * 2), narrow: true };
  }
  return { left: gutterWidth, width: PEEK_MAX_WIDTH, narrow: false };
}
