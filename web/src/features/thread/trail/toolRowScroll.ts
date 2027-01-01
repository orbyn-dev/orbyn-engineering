import { viewportBounds } from "../../../ui/usePopover";

/** Dispatched on a scroller when `revealToolRow` adjusts its `scrollTop` for keyboard/sheet return focus. */
export const TRANSCRIPT_REVEAL_SCROLL_EVENT = "orbyn:transcript-reveal-scroll";

/** Visual-to-local scale factor for a scroller under CSS `zoom`, avoiding border/rounding drift. */
export function scrollerScale(element: HTMLElement | null, cssScale = viewportBounds().scale): number {
  if (!element) return cssScale;
  const boxHeight = element.offsetHeight > 0 ? element.offsetHeight : element.clientHeight;
  if (boxHeight <= 0) return cssScale;
  const rectHeight = element.getBoundingClientRect().height;
  if (rectHeight <= 0) return cssScale;
  const cssDiff = Math.abs(rectHeight - boxHeight * cssScale);
  const unscaledDiff = Math.abs(rectHeight - boxHeight);
  if (cssDiff <= Math.max(1, cssScale) && cssDiff <= unscaledDiff) return cssScale;
  if (unscaledDiff <= 1) return 1;
  return rectHeight / boxHeight;
}

const TOP_CLEARANCE_PX = 8;
const BOTTOM_CLEARANCE_PX = 12;
const JUMP_CLEARANCE_PX = 12;
const COMPOSER_CLEARANCE_PX = 8;
const TOLERANCE_PX = 0.5;

function scrollableAncestors(row: HTMLElement): HTMLElement[] {
  const out: HTMLElement[] = [];
  for (let node = row.parentElement; node && node !== document.documentElement; node = node.parentElement) {
    if (node.clientHeight <= 0 || node.scrollHeight <= node.clientHeight + 1) continue;
    if (node.classList.contains("transcript")) {
      out.push(node);
      continue;
    }
    const overflowY = getComputedStyle(node).overflowY;
    if (overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay") out.push(node);
  }
  const root = (document.scrollingElement as HTMLElement | null) ?? document.documentElement;
  if (root && root.clientHeight > 0 && root.scrollHeight > root.clientHeight + 1 && !out.includes(root)) {
    out.push(root);
  }
  return out;
}

function unobstructedVerticalBounds(
  scroller: HTMLElement,
  row: HTMLElement,
  scale: number,
): { top: number; bottom: number; pxScale: number } | null {
  const isRoot = scroller === document.documentElement || scroller === document.scrollingElement;
  const sRect = scroller.getBoundingClientRect();
  if (!isRoot && sRect.height <= 0) return null;
  const pxScale = isRoot ? scale : scrollerScale(scroller, scale);
  const vv = window.visualViewport;
  const vpTop = Math.max(0, vv?.offsetTop ?? 0);
  const vpBottom = Math.min(window.innerHeight, vpTop + (vv?.height ?? window.innerHeight));
  const boxTop = isRoot ? vpTop : Math.max(sRect.top, vpTop);
  const boxBottom = isRoot ? vpBottom : Math.min(sRect.bottom, vpBottom);

  let top = boxTop + TOP_CLEARANCE_PX * pxScale;
  let bottom = boxBottom - BOTTOM_CLEARANCE_PX * pxScale;

  if (scroller.classList.contains("transcript")) {
    const pin = scroller.querySelector<HTMLElement>(".ledger-pin");
    if (pin) {
      const pinRect = pin.getBoundingClientRect();
      if (pinRect.height > 0 && pinRect.bottom > sRect.top && pinRect.bottom < sRect.bottom) {
        top = Math.max(top, pinRect.bottom + TOP_CLEARANCE_PX * pxScale);
      }
    }
    const wrap = scroller.closest<HTMLElement>(".transcript-wrap");
    const jump = wrap?.querySelector<HTMLElement>(":scope > .jump");
    if (jump) {
      const jumpRect = jump.getBoundingClientRect();
      if (jumpRect.height > 0 && jumpRect.top < sRect.bottom) {
        bottom = Math.min(bottom, jumpRect.top - JUMP_CLEARANCE_PX * pxScale);
      }
    }
  }

  const main = row.closest<HTMLElement>(".thread-main");
  if (main) {
    const topbar = main.querySelector<HTMLElement>(":scope > .topbar");
    if (topbar && !scroller.contains(topbar)) {
      const topRect = topbar.getBoundingClientRect();
      if (topRect.height > 0 && topRect.bottom > boxTop && topRect.bottom < boxBottom) {
        top = Math.max(top, topRect.bottom + TOP_CLEARANCE_PX * pxScale);
      }
    }
    const composer = main.querySelector<HTMLElement>(".composer-lane") ?? main.querySelector<HTMLElement>(".composer");
    if (composer && !scroller.contains(composer)) {
      const compRect = composer.getBoundingClientRect();
      if (compRect.height > 0 && compRect.top > boxTop && compRect.top < boxBottom) {
        bottom = Math.min(bottom, compRect.top - COMPOSER_CLEARANCE_PX * pxScale);
      }
    }
  }

  return { top, bottom, pxScale };
}

function verticalOverflow(
  row: HTMLElement,
  bounds: { top: number; bottom: number; pxScale: number },
): { delta: number; tight: boolean } {
  const rect = row.getBoundingClientRect();
  if (rect.height <= 0) return { delta: 0, tight: false };
  if (bounds.bottom <= bounds.top || rect.height > bounds.bottom - bounds.top) {
    const delta = rect.top - bounds.top;
    return { delta: Math.abs(delta) > Math.max(TOLERANCE_PX, bounds.pxScale * 0.5) ? delta : 0, tight: true };
  }
  if (rect.top < bounds.top - TOLERANCE_PX) return { delta: rect.top - bounds.top, tight: false };
  if (rect.bottom > bounds.bottom + TOLERANCE_PX) return { delta: rect.bottom - bounds.bottom, tight: false };
  return { delta: 0, tight: false };
}

/**
 * Scrolls the transcript (and any outer scroller at narrow zoomed widths) only when `row`
 * is outside the unobstructed area above Jump to latest and the composer.
 */
export function revealToolRow(row: HTMLElement): boolean {
  const rect = row.getBoundingClientRect();
  if (rect.height <= 0) return false;
  const { scale } = viewportBounds();
  let moved = false;
  for (const scroller of scrollableAncestors(row)) {
    const bounds = unobstructedVerticalBounds(scroller, row, scale);
    if (!bounds) continue;
    const { delta: deltaVisual, tight } = verticalOverflow(row, bounds);
    if (deltaVisual === 0) continue;
    const before = scroller.scrollTop;
    const maxTop = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
    const rawTop = before + deltaVisual / bounds.pxScale;
    const rounded = tight ? Math.round(rawTop) : deltaVisual < 0 ? Math.floor(rawTop) : Math.ceil(rawTop);
    const nextTop = Math.min(maxTop, Math.max(0, rounded));
    if (Math.abs(nextTop - before) * bounds.pxScale > TOLERANCE_PX) {
      scroller.scrollTop = nextTop;
      scroller.dispatchEvent(new CustomEvent(TRANSCRIPT_REVEAL_SCROLL_EVENT));
      moved = true;
    }
  }
  return moved;
}
