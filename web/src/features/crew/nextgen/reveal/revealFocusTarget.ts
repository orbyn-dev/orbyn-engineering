import { useCallback, useEffect, useMemo, useRef } from "react";
import { viewportBounds } from "../../../../ui/usePopover";

const REVEAL_CLEARANCE = 10;

const positivePx = (value: string): number => {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
};

function targetClearance(target: HTMLElement): { start: number; end: number } {
  const style = getComputedStyle(target);
  const outlineWidth = style.outlineStyle === "none" ? 0 : positivePx(style.outlineWidth);
  const outlinePad = outlineWidth + (outlineWidth > 0 ? positivePx(style.outlineOffset) : 0);
  return {
    start: Math.max(REVEAL_CLEARANCE, positivePx(style.scrollMarginBlockStart || style.scrollMarginTop), outlinePad),
    end: Math.max(REVEAL_CLEARANCE, positivePx(style.scrollMarginBlockEnd || style.scrollMarginBottom), outlinePad),
  };
}

function isVerticalScroller(el: HTMLElement): boolean {
  if (el === document.scrollingElement || el === document.documentElement || el === document.body) return false;
  if (el.scrollHeight <= el.clientHeight) return false;
  const overflowY = getComputedStyle(el).overflowY;
  if (overflowY === "hidden" || overflowY === "clip") return false;
  return el.classList.contains("ch-body") || overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay";
}

function computeRevealDelta(
  topLocal: number,
  bottomLocal: number,
  visibleTopLocal: number,
  visibleBottomLocal: number,
  clearance: { start: number; end: number },
): number {
  const needTop = topLocal - clearance.start;
  const needBottom = bottomLocal + clearance.end;
  if (needTop < visibleTopLocal) return needTop - visibleTopLocal;
  if (needBottom > visibleBottomLocal) return Math.min(needBottom - visibleBottomLocal, Math.max(0, needTop - visibleTopLocal));
  return 0;
}

function applyScrollDelta(scroller: HTMLElement, delta: number, target: HTMLElement, rectBefore: DOMRect): number {
  if (delta === 0 || scroller.scrollHeight <= scroller.clientHeight) return 0;
  const beforeTop = scroller.scrollTop;
  const nextTop = Math.min(Math.max(0, scroller.scrollHeight - scroller.clientHeight), Math.max(0, beforeTop + delta));
  if (nextTop === beforeTop) return 0;
  scroller.scrollTop = nextTop;
  const applied = scroller.scrollTop - beforeTop;
  if (applied === 0) return 0;
  const rectAfter = target.getBoundingClientRect();
  return rectAfter.top === rectBefore.top && rectAfter.bottom === rectBefore.bottom ? applied : 0;
}

/** Reveals an intended focus target with outline clearance in scrollers and the zoomed viewport while focus remains on it. */
export function revealFocusedElement(target: HTMLElement | null): void {
  if (!target || !target.isConnected || document.activeElement !== target) return;
  const initialRect = target.getBoundingClientRect();
  if (initialRect.width === 0 && initialRect.height === 0) return;
  const { scale, height: viewportHeight } = viewportBounds();
  if (viewportHeight <= 0) return;
  const clearance = targetClearance(target);
  let virtualShift = 0;

  for (let node = target.parentElement; node; node = node.parentElement) {
    if (!isVerticalScroller(node)) continue;
    const rectBefore = target.getBoundingClientRect();
    const scrollerRect = node.getBoundingClientRect();
    const hasBox = scrollerRect.width > 0 || scrollerRect.height > 0;
    const visibleTop = hasBox ? Math.max(scrollerRect.top / scale, 0) : 0;
    const visibleBottom = hasBox ? Math.min(scrollerRect.bottom / scale, viewportHeight) : viewportHeight;
    if (visibleBottom <= visibleTop) continue;
    const delta = computeRevealDelta(rectBefore.top / scale - virtualShift, rectBefore.bottom / scale - virtualShift, visibleTop, visibleBottom, clearance);
    virtualShift += applyScrollDelta(node, delta, target, rectBefore);
  }

  const finalRect = target.getBoundingClientRect();
  const remainingDelta = computeRevealDelta(finalRect.top / scale - virtualShift, finalRect.bottom / scale - virtualShift, 0, viewportHeight, clearance);
  if (remainingDelta === 0) return;
  const rootScroller = document.scrollingElement instanceof HTMLElement ? document.scrollingElement : null;
  if (rootScroller) virtualShift += applyScrollDelta(rootScroller, remainingDelta * scale, target, finalRect) / scale;

  const postRect = target.getBoundingClientRect();
  const stillClipped = computeRevealDelta(postRect.top / scale - virtualShift, postRect.bottom / scale - virtualShift, 0, viewportHeight, clearance);
  if (Math.abs(stillClipped) > 0.5) target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/** Tracks a focused Back button or Activity opener across async settling and reveals it only while focus stays on it. */
export function useRevealTracker() {
  const targetRef = useRef<HTMLButtonElement | null>(null);
  const rafRef = useRef<number | null>(null);

  const cancelFrame = useCallback(() => {
    if (rafRef.current !== null && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
  }, []);

  const clear = useCallback(() => {
    cancelFrame();
    targetRef.current = null;
  }, [cancelFrame]);

  useEffect(() => {
    const onFocusIn = (event: FocusEvent) => { if (targetRef.current && event.target !== targetRef.current) clear(); };
    const onFocusOut = (event: FocusEvent) => {
      if (targetRef.current && event.target === targetRef.current && event.relatedTarget !== targetRef.current) clear();
    };
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("focusout", onFocusOut);
    return () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("focusout", onFocusOut);
      cancelFrame();
    };
  }, [clear, cancelFrame]);

  const reveal = useCallback((clearAfterFrame: boolean) => {
    const target = targetRef.current;
    if (!target) return;
    if (!target.isConnected || document.activeElement !== target) { clear(); return; }
    revealFocusedElement(target);
    cancelFrame();
    if (typeof requestAnimationFrame !== "function") { if (clearAfterFrame) targetRef.current = null; return; }
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      if (targetRef.current === target && target.isConnected && document.activeElement === target) revealFocusedElement(target);
      if (clearAfterFrame || document.activeElement !== target) targetRef.current = null;
    });
  }, [clear, cancelFrame]);

  const arm = useCallback((button: HTMLButtonElement | null, clearAfterFrame = false) => {
    clear();
    if (!button || document.activeElement !== button) return;
    targetRef.current = button;
    reveal(clearAfterFrame);
  }, [clear, reveal]);

  return useMemo(() => ({ arm, reveal, clear }), [arm, reveal, clear]);
}
