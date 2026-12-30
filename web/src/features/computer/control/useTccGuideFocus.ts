import { useCallback, useLayoutEffect, useRef, type RefObject } from "react";
import { viewportBounds } from "../../../ui/usePopover";

export interface UseTccGuideFocusOptions {
  opening: boolean;
  companionOpen: boolean;
}

export interface UseTccGuideFocusResult {
  grantButtonRef: RefObject<HTMLButtonElement | null>;
  dismissButtonRef: RefObject<HTMLButtonElement | null>;
  markOpenPending: () => void;
  markDismissPending: () => void;
  clearPendingAction: () => void;
}

/** Local pre-zoom CSS px clearance beyond the button box (covers 2px outline + 2px offset plus margin). */
const OUTLINE_CLEARANCE_PX = 10;

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max);
}

function isScrollableAxis(overflow: string, scrollSize: number, clientSize: number): boolean {
  return (overflow === "auto" || overflow === "scroll" || overflow === "overlay") && scrollSize > clientSize;
}

/**
 * Minimal signed scroll delta (in local pre-zoom CSS px) to bring `[elStart, elEnd]`
 * plus `clearance` inside `[viewStart, viewEnd]`, returning `0` when already visible.
 */
function revealDelta(
  elStart: number,
  elEnd: number,
  viewStart: number,
  viewEnd: number,
  clearance: number,
): number {
  const viewSize = viewEnd - viewStart;
  const elSize = elEnd - elStart;
  if (viewSize <= 0 || elSize <= 0) return 0;
  const pad = Math.min(clearance, Math.max(0, (viewSize - elSize) / 2));
  const needStart = elStart - pad;
  const needEnd = elEnd + pad;
  if (needStart < viewStart) {
    return Math.floor(needStart - viewStart);
  }
  if (needEnd > viewEnd) {
    const raw = Math.min(needEnd - viewEnd, needStart - viewStart);
    return raw > 0 ? Math.ceil(raw) : 0;
  }
  return 0;
}

/**
 * Reveals `el` (plus its focus outline clearance) within its scrolling containers and the
 * scaled viewport when clipped, converting `getBoundingClientRect()` viewport px into local
 * pre-zoom CSS px via `viewportBounds()` so `scrollTop`/`scrollLeft` match CSS `zoom`.
 */
function revealFocusedControl(el: HTMLElement): void {
  const initialRect = el.getBoundingClientRect();
  if (initialRect.width <= 0 || initialRect.height <= 0) return;
  if (getComputedStyle(el).position === "fixed") return;

  const { scale, width: viewportWidth, height: viewportHeight } = viewportBounds();
  let offsetX = 0;
  let offsetY = 0;
  let isFixed = false;

  for (let node = el.parentElement; node && node !== document.documentElement; node = node.parentElement) {
    const style = getComputedStyle(node);
    const canScrollY = isScrollableAxis(style.overflowY, node.scrollHeight, node.clientHeight);
    const canScrollX = isScrollableAxis(style.overflowX, node.scrollWidth, node.clientWidth);

    if (canScrollY || canScrollX) {
      const elRect = el.getBoundingClientRect();
      const nodeRect = node.getBoundingClientRect();
      const elLeft = elRect.left / scale - offsetX;
      const elRight = elRect.right / scale - offsetX;
      const elTop = elRect.top / scale - offsetY;
      const elBottom = elRect.bottom / scale - offsetY;

      const innerLeft = nodeRect.left / scale + node.clientLeft;
      const innerWidth =
        node.clientWidth > 0 ? node.clientWidth : Math.max(0, nodeRect.width / scale - node.clientLeft);
      const innerRight = innerLeft + innerWidth;

      const innerTop = nodeRect.top / scale + node.clientTop;
      const innerHeight =
        node.clientHeight > 0 ? node.clientHeight : Math.max(0, nodeRect.height / scale - node.clientTop);
      const innerBottom = innerTop + innerHeight;

      const clippedX = Math.min(viewportWidth, innerRight) > Math.max(0, innerLeft);
      const viewLeft = clippedX ? Math.max(0, innerLeft) : innerLeft;
      const viewRight = clippedX ? Math.min(viewportWidth, innerRight) : innerRight;

      const clippedY = Math.min(viewportHeight, innerBottom) > Math.max(0, innerTop);
      const viewTop = clippedY ? Math.max(0, innerTop) : innerTop;
      const viewBottom = clippedY ? Math.min(viewportHeight, innerBottom) : innerBottom;

      let appliedX = 0;
      let appliedY = 0;

      if (canScrollX) {
        const deltaX = revealDelta(elLeft, elRight, viewLeft, viewRight, OUTLINE_CLEARANCE_PX);
        if (deltaX !== 0) {
          const prevLeft = node.scrollLeft;
          const maxLeft = Math.max(0, node.scrollWidth - innerWidth);
          const nextLeft = clamp(prevLeft + deltaX, 0, maxLeft);
          if (nextLeft !== prevLeft) {
            node.scrollLeft = nextLeft;
            appliedX = node.scrollLeft - prevLeft;
          }
        }
      }

      if (canScrollY) {
        const deltaY = revealDelta(elTop, elBottom, viewTop, viewBottom, OUTLINE_CLEARANCE_PX);
        if (deltaY !== 0) {
          const prevTop = node.scrollTop;
          const maxTop = Math.max(0, node.scrollHeight - innerHeight);
          const nextTop = clamp(prevTop + deltaY, 0, maxTop);
          if (nextTop !== prevTop) {
            node.scrollTop = nextTop;
            appliedY = node.scrollTop - prevTop;
          }
        }
      }

      if (appliedX !== 0 || appliedY !== 0) {
        const afterRect = el.getBoundingClientRect();
        if (appliedX !== 0 && Math.abs(afterRect.left - elRect.left) < 0.01) offsetX += appliedX;
        if (appliedY !== 0 && Math.abs(afterRect.top - elRect.top) < 0.01) offsetY += appliedY;
      }
    }

    if (style.position === "fixed") {
      isFixed = true;
      break;
    }
  }

  if (isFixed) return;

  const root = (document.scrollingElement as HTMLElement | null) ?? document.documentElement;
  if (!root) return;
  const rootCanScrollY = root.scrollHeight > root.clientHeight;
  const rootCanScrollX = root.scrollWidth > root.clientWidth;
  if (!rootCanScrollY && !rootCanScrollX) return;

  const elRect = el.getBoundingClientRect();
  if (rootCanScrollX) {
    const deltaX = revealDelta(
      elRect.left / scale - offsetX,
      elRect.right / scale - offsetX,
      0,
      viewportWidth,
      OUTLINE_CLEARANCE_PX,
    );
    if (deltaX !== 0) {
      const prevLeft = root.scrollLeft;
      const maxLeft = Math.max(0, root.scrollWidth - root.clientWidth);
      const nextLeft = clamp(prevLeft + deltaX, 0, maxLeft);
      if (nextLeft !== prevLeft) root.scrollLeft = nextLeft;
    }
  }
  if (rootCanScrollY) {
    const deltaY = revealDelta(
      elRect.top / scale - offsetY,
      elRect.bottom / scale - offsetY,
      0,
      viewportHeight,
      OUTLINE_CLEARANCE_PX,
    );
    if (deltaY !== 0) {
      const prevTop = root.scrollTop;
      const maxTop = Math.max(0, root.scrollHeight - root.clientHeight);
      const nextTop = clamp(prevTop + deltaY, 0, maxTop);
      if (nextTop !== prevTop) root.scrollTop = nextTop;
    }
  }
}

function focusAndRevealControl(button: HTMLButtonElement): void {
  button.focus({ preventScroll: true });
  revealFocusedControl(button);
}

function isFocusDropped(active: Element | null): boolean {
  return (
    !active ||
    active === document.body ||
    active === document.documentElement ||
    !active.isConnected
  );
}

function canFocusButton(btn: HTMLButtonElement | null): btn is HTMLButtonElement {
  return Boolean(btn && btn.isConnected && !btn.disabled && !btn.closest("[inert], [hidden]"));
}

/**
 * Keeps keyboard focus anchored on the Computer Use grant guide controls across
 * async open/dismiss transitions and unexpected companion closures (such as
 * first- or second-step TCC errors unmounting "Dismiss guide"), without stealing
 * focus when the user deliberately moves elsewhere or when hosted inside a
 * hidden or inert ancestor.
 */
export function useTccGuideFocus({
  opening,
  companionOpen,
}: UseTccGuideFocusOptions): UseTccGuideFocusResult {
  const grantButtonRef = useRef<HTMLButtonElement>(null);
  const dismissButtonRef = useRef<HTMLButtonElement>(null);
  const pendingGuideActionRef = useRef<"open" | "dismiss" | null>(null);
  const prevCompanionOpenRef = useRef(companionOpen);
  const guideOwnedFocusRef = useRef(false);
  const blurPendingTargetRef = useRef<HTMLButtonElement | null>(null);
  const blurCheckSeqRef = useRef(0);
  const windowBlurredRef = useRef(false);

  // If a guide button was programmatically blurred to body before the commit that closes
  // the guide (before any microtask drained), clear ownership before layout effects run.
  const pendingBlurTarget = blurPendingTargetRef.current;
  if (
    prevCompanionOpenRef.current &&
    !companionOpen &&
    pendingBlurTarget &&
    pendingBlurTarget.isConnected &&
    !pendingBlurTarget.disabled &&
    !windowBlurredRef.current &&
    document.activeElement !== pendingBlurTarget &&
    document.activeElement !== grantButtonRef.current &&
    document.activeElement !== dismissButtonRef.current
  ) {
    guideOwnedFocusRef.current = false;
    blurPendingTargetRef.current = null;
  }

  useLayoutEffect(() => {
    const wasCompanionOpen = prevCompanionOpenRef.current;
    prevCompanionOpenRef.current = companionOpen;
    const guideClosed = wasCompanionOpen && !companionOpen;
    const ownedFocusBeforeClose = guideOwnedFocusRef.current;
    if (!companionOpen) guideOwnedFocusRef.current = false;

    const action = pendingGuideActionRef.current;
    if (action && opening) return;

    const active = document.activeElement;
    const activeIsGuideButton =
      active === grantButtonRef.current || active === dismissButtonRef.current;
    const focusDropped = isFocusDropped(active) || activeIsGuideButton;

    if (action === "open") {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (companionOpen && canFocusButton(dismissButtonRef.current)) {
        focusAndRevealControl(dismissButtonRef.current);
      } else if (!companionOpen && canFocusButton(grantButtonRef.current)) {
        focusAndRevealControl(grantButtonRef.current);
      }
      return;
    }

    if (action === "dismiss" && !companionOpen) {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (canFocusButton(grantButtonRef.current)) {
        focusAndRevealControl(grantButtonRef.current);
      }
      return;
    }

    if (guideClosed && ownedFocusBeforeClose && isFocusDropped(active)) {
      if (canFocusButton(grantButtonRef.current)) {
        focusAndRevealControl(grantButtonRef.current);
      }
    }
  }, [opening, companionOpen]);

  useLayoutEffect(() => {
    if (!companionOpen) {
      blurPendingTargetRef.current = null;
      windowBlurredRef.current = false;
      return;
    }
    const buttons = [grantButtonRef.current, dismissButtonRef.current].filter(
      (btn): btn is HTMLButtonElement => Boolean(btn),
    );
    let disposed = false;
    windowBlurredRef.current = false;
    const clearPendingBlur = () => {
      blurCheckSeqRef.current += 1;
      blurPendingTargetRef.current = null;
    };
    const isGuideButton = (node: unknown): boolean =>
      node instanceof Node && buttons.some((btn) => btn === node);
    const syncFromActive = () => {
      guideOwnedFocusRef.current = isGuideButton(document.activeElement);
    };
    syncFromActive();

    const onWindowBlur = () => {
      windowBlurredRef.current = true;
    };
    const onWindowFocus = () => {
      windowBlurredRef.current = false;
    };
    const onFocus = () => {
      windowBlurredRef.current = false;
      clearPendingBlur();
      guideOwnedFocusRef.current = true;
    };
    const onBlur = (event: FocusEvent) => {
      const target = event.currentTarget as HTMLButtonElement;
      const next = event.relatedTarget;
      if (next instanceof Node) {
        if (isGuideButton(next)) return;
        clearPendingBlur();
        guideOwnedFocusRef.current = false;
        return;
      }
      if (!target.isConnected || target.disabled || windowBlurredRef.current || document.activeElement === target) {
        return;
      }
      if (!guideOwnedFocusRef.current) return;
      // Chromium emits blur on a focused button with relatedTarget=null, isConnected=true,
      // and activeElement=body right before detaching it during React commitDeletionEffects.
      // Defer clearing via microtask so synchronous unmount-triggered blur preserves ownership
      // for the layout effect, while an actual .blur() on a mounted button still clears it.
      const token = ++blurCheckSeqRef.current;
      blurPendingTargetRef.current = target;
      queueMicrotask(() => {
        if (disposed || blurCheckSeqRef.current !== token) return;
        if (blurPendingTargetRef.current === target) {
          blurPendingTargetRef.current = null;
        }
        if (
          target.isConnected &&
          !target.disabled &&
          !windowBlurredRef.current &&
          document.activeElement !== target &&
          !isGuideButton(document.activeElement)
        ) {
          guideOwnedFocusRef.current = false;
        }
      });
    };
    const onDocumentFocusIn = (event: FocusEvent) => {
      windowBlurredRef.current = false;
      clearPendingBlur();
      guideOwnedFocusRef.current = isGuideButton(event.target);
    };

    for (const btn of buttons) {
      btn.addEventListener("focus", onFocus);
      btn.addEventListener("blur", onBlur);
    }
    document.addEventListener("focusin", onDocumentFocusIn, true);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    return () => {
      disposed = true;
      clearPendingBlur();
      for (const btn of buttons) {
        btn.removeEventListener("focus", onFocus);
        btn.removeEventListener("blur", onBlur);
      }
      document.removeEventListener("focusin", onDocumentFocusIn, true);
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
    };
  }, [companionOpen]);

  const markOpenPending = useCallback(() => {
    pendingGuideActionRef.current = "open";
  }, []);
  const markDismissPending = useCallback(() => {
    pendingGuideActionRef.current = "dismiss";
  }, []);
  const clearPendingAction = useCallback(() => {
    pendingGuideActionRef.current = null;
  }, []);

  return {
    grantButtonRef,
    dismissButtonRef,
    markOpenPending,
    markDismissPending,
    clearPendingAction,
  };
}
