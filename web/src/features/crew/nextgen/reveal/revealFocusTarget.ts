import { useCallback, useEffect, useMemo, useRef } from "react";
import { viewportBounds } from "../../../../ui/usePopover";

const REVEAL_CLEARANCE = 10;
const SETTLE_IDLE_MS = 1200;
const MAX_SETTLE_MS = 3500;
const SCROLL_KEYS = new Set(["ArrowDown", "ArrowUp", "PageDown", "PageUp", "Home", "End"]);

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

function isScrollContainer(el: HTMLElement): boolean {
  if (el === document.scrollingElement || el === document.documentElement || el === document.body) return false;
  const overflowY = getComputedStyle(el).overflowY;
  if (overflowY === "hidden" || overflowY === "clip") return false;
  return el.classList.contains("ch-body") || el.classList.contains("ch-body-flush") || overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay";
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
  if (initialRect.height <= 0) return;
  const { scale, height: viewportHeight } = viewportBounds();
  if (viewportHeight <= 0) return;
  const clearance = targetClearance(target);
  let virtualShift = 0;
  const scrollAncestors: Array<{ el: HTMLElement; shiftAfter: number }> = [];

  for (let node = target.parentElement; node; node = node.parentElement) {
    if (!isScrollContainer(node)) continue;
    if (node.scrollHeight > node.clientHeight) {
      const rectBefore = target.getBoundingClientRect();
      const scrollerRect = node.getBoundingClientRect();
      const hasBox = scrollerRect.width > 0 || scrollerRect.height > 0;
      const visibleTop = hasBox ? Math.max(scrollerRect.top / scale, 0) : 0;
      const visibleBottom = hasBox ? Math.min(scrollerRect.bottom / scale, viewportHeight) : viewportHeight;
      if (visibleBottom > visibleTop) {
        const delta = computeRevealDelta(rectBefore.top / scale - virtualShift, rectBefore.bottom / scale - virtualShift, visibleTop, visibleBottom, clearance);
        virtualShift += applyScrollDelta(node, delta, target, rectBefore);
      }
    }
    scrollAncestors.push({ el: node, shiftAfter: virtualShift });
  }

  const finalRect = target.getBoundingClientRect();
  const remainingDelta = computeRevealDelta(finalRect.top / scale - virtualShift, finalRect.bottom / scale - virtualShift, 0, viewportHeight, clearance);
  if (remainingDelta !== 0) {
    const rootScroller = document.scrollingElement instanceof HTMLElement ? document.scrollingElement : null;
    if (rootScroller) virtualShift += applyScrollDelta(rootScroller, remainingDelta * scale, target, finalRect) / scale;
  }

  const postRect = target.getBoundingClientRect();
  const targetTop = postRect.top / scale - virtualShift;
  const targetBottom = postRect.bottom / scale - virtualShift;
  const clippedInViewport = Math.abs(computeRevealDelta(targetTop, targetBottom, 0, viewportHeight, clearance)) > 0.5;
  const clippedInAncestor = scrollAncestors.some(({ el: ancestor, shiftAfter }) => {
    const ancestorRect = ancestor.getBoundingClientRect();
    if (ancestorRect.height <= 0) return false;
    const outerShift = virtualShift - shiftAfter;
    const visibleTop = Math.max(ancestorRect.top / scale - outerShift, 0);
    const visibleBottom = Math.min(ancestorRect.bottom / scale - outerShift, viewportHeight);
    if (visibleBottom <= visibleTop) return false;
    const canScroll = ancestor.scrollHeight > ancestor.clientHeight || (ancestor.scrollHeight === 0 && ancestor.clientHeight === 0);
    const margin = canScroll ? clearance : { start: 0.5, end: 0.5 };
    return Math.abs(computeRevealDelta(targetTop, targetBottom, visibleTop, visibleBottom, margin)) > 0.5;
  });
  if (clippedInViewport || clippedInAncestor) target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/** Tracks a focused Back button or Activity opener across async settling and reveals it only while focus stays on it. */
export function useRevealTracker() {
  const targetRef = useRef<HTMLButtonElement | null>(null);
  const rafRef = useRef<number | null>(null);
  const settleTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const settleDeadlineRef = useRef<number | null>(null);
  const settledRef = useRef(false);
  const revealingRef = useRef(false);
  const resizeObserverRef = useRef<ResizeObserver | null>(null);
  const mutationObserverRef = useRef<MutationObserver | null>(null);
  const cleanupListenersRef = useRef<(() => void) | null>(null);

  const cancelFrame = useCallback(() => {
    if (rafRef.current !== null && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
  }, []);

  const clearSettleTimer = useCallback(() => {
    if (settleTimerRef.current !== null) {
      clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
  }, []);

  const clear = useCallback(() => {
    cancelFrame();
    clearSettleTimer();
    settleDeadlineRef.current = null;
    resizeObserverRef.current?.disconnect();
    resizeObserverRef.current = null;
    mutationObserverRef.current?.disconnect();
    mutationObserverRef.current = null;
    cleanupListenersRef.current?.();
    cleanupListenersRef.current = null;
    settledRef.current = false;
    targetRef.current = null;
  }, [cancelFrame, clearSettleTimer]);

  const runReveal = useCallback((target: HTMLButtonElement) => {
    if (revealingRef.current) return;
    if (targetRef.current !== target || !target.isConnected || document.activeElement !== target) {
      clear();
      return;
    }
    revealingRef.current = true;
    try {
      revealFocusedElement(target);
    } finally {
      revealingRef.current = false;
    }
  }, [clear]);

  const scheduleFrameReveal = useCallback((target: HTMLButtonElement) => {
    cancelFrame();
    if (typeof requestAnimationFrame !== "function") return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      runReveal(target);
    });
  }, [cancelFrame, runReveal]);

  const resetSettleTimer = useCallback(() => {
    clearSettleTimer();
    const now = Date.now();
    if (settleDeadlineRef.current === null) settleDeadlineRef.current = now + MAX_SETTLE_MS;
    const remaining = settleDeadlineRef.current - now;
    if (remaining <= 0) {
      clear();
      return;
    }
    settleTimerRef.current = setTimeout(() => {
      settleTimerRef.current = null;
      clear();
    }, Math.min(SETTLE_IDLE_MS, remaining));
  }, [clear, clearSettleTimer]);

  const observe = useCallback((button: HTMLButtonElement) => {
    const onFocusIn = (event: FocusEvent) => {
      if (targetRef.current && event.target !== targetRef.current) clear();
    };
    const onFocusOut = (event: FocusEvent) => {
      if (targetRef.current && event.target === targetRef.current && event.relatedTarget !== targetRef.current) clear();
    };
    const onUserScrollIntent = () => {
      clear();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (SCROLL_KEYS.has(event.key)) clear();
    };
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("focusout", onFocusOut);
    window.addEventListener("wheel", onUserScrollIntent, { capture: true, passive: true });
    window.addEventListener("touchstart", onUserScrollIntent, { capture: true, passive: true });
    window.addEventListener("touchmove", onUserScrollIntent, { capture: true, passive: true });
    window.addEventListener("pointerdown", onUserScrollIntent, { capture: true, passive: true });
    window.addEventListener("keydown", onKeyDown, true);
    cleanupListenersRef.current = () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("focusout", onFocusOut);
      window.removeEventListener("wheel", onUserScrollIntent, true);
      window.removeEventListener("touchstart", onUserScrollIntent, true);
      window.removeEventListener("touchmove", onUserScrollIntent, true);
      window.removeEventListener("pointerdown", onUserScrollIntent, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };

    const recordsRoot = button.closest<HTMLElement>(".cng-records, .cng-dest");
    const activityRoot = button.closest<HTMLElement>(".ch-body, .ch-body-flush, main") ?? recordsRoot ?? button.parentElement;

    const handleLayoutShift = () => {
      if (targetRef.current !== button || !button.isConnected || document.activeElement !== button) {
        clear();
        return;
      }
      if (settledRef.current && settleDeadlineRef.current !== null && Date.now() >= settleDeadlineRef.current) {
        clear();
        return;
      }
      runReveal(button);
      scheduleFrameReveal(button);
      if (settledRef.current) resetSettleTimer();
    };

    if (typeof ResizeObserver === "function") {
      const ro = new ResizeObserver(handleLayoutShift);
      const observed = new Set<Element>();
      for (const el of [activityRoot, recordsRoot, button]) {
        if (el && !observed.has(el)) {
          observed.add(el);
          ro.observe(el);
        }
      }
      resizeObserverRef.current = ro;
    }

    if (typeof MutationObserver === "function" && activityRoot) {
      const mo = new MutationObserver(handleLayoutShift);
      mo.observe(activityRoot, { childList: true, subtree: true, characterData: true });
      mutationObserverRef.current = mo;
    }
  }, [clear, resetSettleTimer, runReveal, scheduleFrameReveal]);

  useEffect(() => clear, [clear]);

  const reveal = useCallback((clearAfterFrame: boolean) => {
    const target = targetRef.current;
    if (!target) return;
    if (!target.isConnected || document.activeElement !== target) {
      clear();
      return;
    }
    settledRef.current = clearAfterFrame;
    runReveal(target);
    scheduleFrameReveal(target);
    if (clearAfterFrame) {
      resetSettleTimer();
    } else {
      settleDeadlineRef.current = null;
      clearSettleTimer();
    }
  }, [clear, clearSettleTimer, resetSettleTimer, runReveal, scheduleFrameReveal]);

  const arm = useCallback((button: HTMLButtonElement | null, clearAfterFrame = false) => {
    clear();
    if (!button || !button.isConnected || document.activeElement !== button) return;
    targetRef.current = button;
    observe(button);
    reveal(clearAfterFrame);
  }, [clear, observe, reveal]);

  return useMemo(() => ({ arm, reveal, clear }), [arm, reveal, clear]);
}
