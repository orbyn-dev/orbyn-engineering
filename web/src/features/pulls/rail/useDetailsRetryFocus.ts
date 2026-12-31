import { useCallback, useEffect, useLayoutEffect, useRef, useState, type FocusEvent as ReactFocusEvent, type RefObject } from "react";
import type { DetailsStatus } from "../model/usePullDetails";

export interface UseDetailsRetryFocusOptions {
  active: boolean;
  status: DetailsStatus;
  phone: boolean;
  targetRef: RefObject<HTMLElement | null>;
  fallbackTargetRef?: RefObject<HTMLElement | null>;
  onRetry: () => void;
}

export interface RetryButtonFocusProps {
  ref: RefObject<HTMLButtonElement | null>;
  onClick: () => void;
  onFocus: () => void;
  onBlur: (event: ReactFocusEvent<HTMLButtonElement>) => void;
}

const isFocusDropped = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

const canFocusControl = (el: HTMLElement | null): el is HTMLElement =>
  Boolean(el && el.isConnected && !(el as HTMLButtonElement).disabled && !el.closest("[hidden], [inert]"));

function focusAndReveal(el: HTMLElement): void {
  el.focus({ preventScroll: true });
  if (document.activeElement !== el) return;
  if (!el.hasAttribute("data-focus-kept")) {
    el.setAttribute("data-focus-kept", "true");
    el.addEventListener("blur", () => el.removeAttribute("data-focus-kept"), { once: true });
  }
  el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/**
 * Preserves and restores focus across `Retry loading details` attempts: restores focus to
 * Retry on repeated failures, moves focus to a stable nearby control on success, survives
 * Chromium pre-removal blur and OS window blur, and respects deliberate focus moves.
 */
export function useDetailsRetryFocus({
  active, status, phone, targetRef, fallbackTargetRef, onRetry,
}: UseDetailsRetryFocusOptions): RetryButtonFocusProps {
  const retryRef = useRef<HTMLButtonElement>(null);
  const pendingRef = useRef(false);
  const movedAwayRef = useRef(false);
  const retryOwnedFocusRef = useRef(false);
  const windowBlurredRef = useRef(false);
  const blurPendingTargetRef = useRef<HTMLButtonElement | null>(null);
  const blurCheckSeqRef = useRef(0);
  const prevActiveRef = useRef(active);
  const prevStatusRef = useRef(status);
  const prevPhoneRef = useRef(phone);
  const wasFailedRef = useRef(active && status === "failed");
  const [retrySeq, setRetrySeq] = useState(0);
  const prevRetrySeqRef = useRef(retrySeq);
  const isFailed = active && status === "failed";
  const trackEvents = active && (status === "failed" || status === "loading");
  const clearPendingBlur = useCallback(() => { blurCheckSeqRef.current += 1; blurPendingTargetRef.current = null; }, []);

  // Drop ownership before layout effects if a mounted Retry was deliberately blurred before commit.
  const pendingBlurTarget = blurPendingTargetRef.current;
  if (
    wasFailedRef.current && (!isFailed || prevPhoneRef.current !== phone) &&
    pendingBlurTarget?.isConnected && !pendingBlurTarget.disabled &&
    !windowBlurredRef.current && !pendingRef.current && document.activeElement !== pendingBlurTarget
  ) {
    retryOwnedFocusRef.current = false;
    blurPendingTargetRef.current = null;
  }

  useEffect(() => {
    windowBlurredRef.current = false;
    if (!trackEvents) return;
    const onWindowBlur = () => { windowBlurredRef.current = true; };
    const onWindowFocus = () => { windowBlurredRef.current = false; };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target;
      if (!(target instanceof Node) || target === document || target === document.body || target === document.documentElement) return;
      windowBlurredRef.current = false;
      const retry = retryRef.current, onRetryBtn = retry !== null && (target === retry || retry.contains(target));
      clearPendingBlur();
      retryOwnedFocusRef.current = onRetryBtn;
      if (pendingRef.current) movedAwayRef.current = !onRetryBtn;
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.button !== 0 || event.pointerType === "touch") return;
      const retry = retryRef.current;
      if (retry && document.activeElement === retry) return;
      const target = event.target as Node | null;
      if (!target || !retry?.contains(target)) {
        retryOwnedFocusRef.current = false;
        if (pendingRef.current) movedAwayRef.current = true;
      }
    };
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [trackEvents, clearPendingBlur]);

  useLayoutEffect(() => {
    const wasActive = prevActiveRef.current, prevStatus = prevStatusRef.current;
    const prevPhone = prevPhoneRef.current, wasFailed = wasFailedRef.current, prevRetrySeq = prevRetrySeqRef.current;
    prevActiveRef.current = active;
    prevStatusRef.current = status;
    prevPhoneRef.current = phone;
    wasFailedRef.current = isFailed;
    prevRetrySeqRef.current = retrySeq;

    if (!active) {
      pendingRef.current = false; movedAwayRef.current = false; retryOwnedFocusRef.current = false; clearPendingBlur();
      return;
    }

    const activeEl = document.activeElement, lost = isFocusDropped(activeEl);
    if (status === "loading") {
      if (wasActive && wasFailed) {
        const owned = (pendingRef.current && !movedAwayRef.current) || (retryOwnedFocusRef.current && lost);
        retryOwnedFocusRef.current = false;
        if (owned && lost) { pendingRef.current = true; movedAwayRef.current = false; }
        else if (!pendingRef.current) movedAwayRef.current = false;
      }
      return;
    }

    if (status === "ready" || status === "idle") {
      const shouldRestore = (pendingRef.current && !movedAwayRef.current) || (wasActive && wasFailed && retryOwnedFocusRef.current);
      pendingRef.current = false; movedAwayRef.current = false; retryOwnedFocusRef.current = false; clearPendingBlur();
      if (shouldRestore && lost) {
        const dest = (canFocusControl(targetRef.current) ? targetRef.current : null)
          ?? (fallbackTargetRef && canFocusControl(fallbackTargetRef.current) ? fallbackTargetRef.current : null);
        if (dest) focusAndReveal(dest);
      }
      return;
    }

    if (status === "failed") {
      const retry = retryRef.current, cameFromRetry = prevStatus === "loading" || retrySeq !== prevRetrySeq;
      const shouldRestoreRetry = (pendingRef.current && !movedAwayRef.current && cameFromRetry)
        || ((prevStatus === "loading" || (wasActive && wasFailed && prevPhone !== phone)) && retryOwnedFocusRef.current && lost);
      if (pendingRef.current && cameFromRetry) { pendingRef.current = false; movedAwayRef.current = false; }
      if (shouldRestoreRetry && canFocusControl(retry) && (lost || activeEl === retry)) {
        if (lost) focusAndReveal(retry);
        if (document.activeElement === retry) retryOwnedFocusRef.current = true;
      }
    }
  }, [active, isFailed, status, phone, retrySeq, targetRef, fallbackTargetRef, clearPendingBlur]);

  const handleClick = useCallback(() => {
    clearPendingBlur();
    const activeEl = document.activeElement, retry = retryRef.current;
    pendingRef.current = (retry !== null && activeEl === retry) || isFocusDropped(activeEl);
    movedAwayRef.current = false;
    setRetrySeq((seq) => seq + 1);
    onRetry();
  }, [clearPendingBlur, onRetry]);

  const handleFocus = useCallback(() => { windowBlurredRef.current = false; clearPendingBlur(); retryOwnedFocusRef.current = true; }, [clearPendingBlur]);

  const handleBlur = useCallback((event: ReactFocusEvent<HTMLButtonElement>) => {
    const target = event.currentTarget, related = event.relatedTarget;
    if (related instanceof Node && related !== target) {
      clearPendingBlur(); retryOwnedFocusRef.current = false;
      if (pendingRef.current) movedAwayRef.current = true;
      return;
    }
    if (related !== null || !target.isConnected || target.disabled || windowBlurredRef.current || document.activeElement === target) return;
    if (!retryOwnedFocusRef.current && !pendingRef.current) return;
    const token = ++blurCheckSeqRef.current;
    blurPendingTargetRef.current = target;
    queueMicrotask(() => {
      if (blurCheckSeqRef.current !== token) return;
      if (blurPendingTargetRef.current === target) blurPendingTargetRef.current = null;
      if (target.isConnected && !target.disabled && !windowBlurredRef.current && document.activeElement !== target) {
        retryOwnedFocusRef.current = false;
        if (pendingRef.current) movedAwayRef.current = true;
      }
    });
  }, [clearPendingBlur]);

  return { ref: retryRef, onClick: handleClick, onFocus: handleFocus, onBlur: handleBlur };
}
