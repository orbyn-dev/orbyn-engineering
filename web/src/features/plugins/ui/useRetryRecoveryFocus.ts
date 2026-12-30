import { useEffect, useLayoutEffect, useRef, type FocusEvent as ReactFocusEvent, type MouseEvent as ReactMouseEvent, type RefObject } from "react";

const FOCUSABLE =
  "button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex]:not([tabindex='-1'])";

const isFocusDropped = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

const canFocus = (el: HTMLElement | null | undefined): el is HTMLElement =>
  Boolean(el && el.isConnected && !el.matches(":disabled"));

export interface UseRetryRecoveryFocusOptions {
  isError: boolean;
  refreshing?: boolean;
  containerRef: RefObject<HTMLElement | null>;
  fallbackRef?: RefObject<HTMLElement | null>;
  recoveryTargetRef?: RefObject<HTMLElement | null>;
}

/**
 * Preserves keyboard focus across Retry failure and recovery, surviving Chromium's pre-removal
 * blur while never stealing focus when the window is blurred or the user moved focus elsewhere.
 */
export function useRetryRecoveryFocus({ isError, refreshing = false, containerRef, fallbackRef, recoveryTargetRef }: UseRetryRecoveryFocusOptions) {
  const retryRef = useRef<HTMLButtonElement | null>(null);
  const ownedRef = useRef(false);
  const pendingBlurRef = useRef<HTMLButtonElement | null>(null);
  const seqRef = useRef(0);
  const winBlurredRef = useRef(false);
  const wasErrorRef = useRef(isError);
  const wasRefreshingRef = useRef(refreshing);

  const clearPendingBlur = () => {
    seqRef.current += 1;
    pendingBlurRef.current = null;
  };
  const isMountedBlur = (el: HTMLButtonElement) =>
    el.isConnected && !el.disabled && !winBlurredRef.current && document.activeElement !== el;

  // Clear ownership before layout effects if Retry was blurred while still mounted right before recovery or repeated failure.
  const pending = pendingBlurRef.current;
  if (((wasErrorRef.current && !isError) || (wasRefreshingRef.current && !refreshing)) && pending && isMountedBlur(pending)) {
    ownedRef.current = false;
    pendingBlurRef.current = null;
  }

  useEffect(() => {
    if (!isError) {
      pendingBlurRef.current = null;
      winBlurredRef.current = false;
      return;
    }
    winBlurredRef.current = false;
    if (retryRef.current && document.activeElement === retryRef.current) ownedRef.current = true;
    const onWindowBlur = () => { winBlurredRef.current = true; };
    const onWindowFocus = () => { winBlurredRef.current = false; };
    const onFocusIn = (event: FocusEvent) => {
      winBlurredRef.current = false;
      clearPendingBlur();
      ownedRef.current = Boolean(retryRef.current && event.target === retryRef.current);
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.isPrimary === false || event.button !== 0 || event.pointerType === "touch") return;
      const btn = retryRef.current;
      if (btn && event.target instanceof Node && btn.contains(event.target)) {
        clearPendingBlur();
        return;
      }
      if (btn && document.activeElement === btn) return;
      clearPendingBlur();
      ownedRef.current = false;
    };
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      seqRef.current += 1;
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [isError]);

  useLayoutEffect(() => {
    const wasError = wasErrorRef.current;
    const wasRefreshing = wasRefreshingRef.current;
    wasErrorRef.current = isError;
    wasRefreshingRef.current = refreshing;
    if (isError) {
      if (!refreshing && wasRefreshing && ownedRef.current && !winBlurredRef.current && isFocusDropped(document.activeElement) && canFocus(retryRef.current)) {
        retryRef.current.focus({ preventScroll: true });
      }
      return;
    }
    if (!wasError) return;
    const hadFocus = ownedRef.current;
    ownedRef.current = false;
    clearPendingBlur();
    if (!hadFocus || winBlurredRef.current || !isFocusDropped(document.activeElement)) return;
    [recoveryTargetRef?.current, containerRef.current?.querySelector<HTMLElement>(FOCUSABLE), fallbackRef?.current]
      .find(canFocus)
      ?.focus({ preventScroll: true });
  }, [isError, refreshing, containerRef, fallbackRef, recoveryTargetRef]);

  const onFocus = () => {
    winBlurredRef.current = false;
    clearPendingBlur();
    ownedRef.current = true;
  };
  const onBlur = (event: ReactFocusEvent<HTMLButtonElement>) => {
    const target = event.currentTarget;
    if (event.relatedTarget instanceof Node && event.relatedTarget !== target) {
      clearPendingBlur();
      ownedRef.current = false;
      return;
    }
    if (event.relatedTarget !== null || !isMountedBlur(target) || !ownedRef.current) return;
    // Chromium emits blur with relatedTarget=null right before detaching a focused button; defer via microtask.
    const token = ++seqRef.current;
    pendingBlurRef.current = target;
    queueMicrotask(() => {
      if (seqRef.current !== token) return;
      if (pendingBlurRef.current === target) pendingBlurRef.current = null;
      if (isMountedBlur(target)) ownedRef.current = false;
    });
  };

  return {
    buttonProps: (targetLabel: string, onRetry: () => unknown) => ({
      ref: retryRef,
      "aria-label": refreshing ? `Retrying ${targetLabel}` : `Retry ${targetLabel}`,
      "aria-busy": refreshing || undefined,
      onFocus,
      onBlur,
      onClick: (event: ReactMouseEvent<HTMLButtonElement>) => {
        if (refreshing) return;
        const active = document.activeElement;
        ownedRef.current = active === event.currentTarget || event.currentTarget.contains(active);
        void onRetry();
      },
      children: refreshing ? "Retrying…" : "Retry",
    }),
  };
}
