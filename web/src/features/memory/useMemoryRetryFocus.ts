import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from "react";

const isFocusLost = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

const canFocusElement = (el: HTMLElement | null): el is HTMLElement =>
  Boolean(
    el && el.isConnected && !(el as HTMLButtonElement).disabled &&
      !el.closest("[hidden], [inert]") && !document.querySelector("dialog[open], [aria-modal='true']"),
  );

function focusAndReveal(el: HTMLElement): void {
  el.focus({ preventScroll: true });
  if (document.activeElement === el) el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

export interface UseMemoryRetryFocusOptions {
  queryKey: string;
  isLoading: boolean;
  isError: boolean;
  error: unknown;
  onRetry: () => void;
  primaryTargetRef: RefObject<HTMLElement | null>;
  fallbackTargetRef: RefObject<HTMLElement | null>;
}

/**
 * Preserves focus across Memory retry transitions (repeated failures, empty/populated
 * recovery, Chromium pre-removal blur, WebKit click blur, OS window blur) without
 * stealing deliberate focus moves.
 */
export function useMemoryRetryFocus({
  queryKey, isLoading, isError, error, onRetry, primaryTargetRef, fallbackTargetRef,
}: UseMemoryRetryFocusOptions) {
  const errorHostRef = useRef<HTMLDivElement>(null);
  const pendingRef = useRef(false);
  const movedAwayRef = useRef(false);
  const retryOwnedFocusRef = useRef(false);
  const windowBlurredRef = useRef(false);
  const blurPendingTargetRef = useRef<HTMLButtonElement | null>(null);
  const blurCheckSeqRef = useRef(0);
  const inErrorCycleRef = useRef(isError);
  const prevKeyRef = useRef(queryKey);
  const wasLoadingRef = useRef(isLoading);
  const prevErrorRef = useRef(error);
  const onRetryRef = useRef(onRetry);
  onRetryRef.current = onRetry;

  const getRetry = useCallback(() => errorHostRef.current?.querySelector<HTMLButtonElement>("button") ?? null, []);
  const clearPendingBlur = useCallback(() => { blurCheckSeqRef.current += 1; blurPendingTargetRef.current = null; }, []);
  const clearOwnedIfMounted = useCallback((retry: HTMLButtonElement) => {
    if (retry.isConnected && !retry.disabled && !windowBlurredRef.current && document.activeElement !== retry) {
      retryOwnedFocusRef.current = false;
      if (pendingRef.current) movedAwayRef.current = true;
    }
  }, []);

  const trackFocus = isError || isLoading;
  useEffect(() => {
    if (!trackFocus) {
      blurPendingTargetRef.current = null;
      windowBlurredRef.current = false;
      return;
    }
    windowBlurredRef.current = false;
    const initialRetry = getRetry();
    if (initialRetry && document.activeElement === initialRetry) retryOwnedFocusRef.current = true;

    const onWindowBlur = () => { windowBlurredRef.current = true; };
    const onWindowFocus = () => { windowBlurredRef.current = false; };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      const retry = getRetry();
      const onRetryBtn = retry !== null && (target === retry || retry.contains(target));
      if (onRetryBtn) clearPendingBlur();
      retryOwnedFocusRef.current = onRetryBtn;
      if (pendingRef.current) movedAwayRef.current = !onRetryBtn;
    };
    const onFocusOut = (event: FocusEvent) => {
      const retry = getRetry();
      if (!retry || event.target !== retry) return;
      const related = event.relatedTarget;
      if (related instanceof Node) {
        clearPendingBlur();
        if (related !== retry) { retryOwnedFocusRef.current = false; if (pendingRef.current) movedAwayRef.current = true; }
        return;
      }
      if (!retry.isConnected || retry.disabled || windowBlurredRef.current || document.activeElement === retry) return;
      if (!retryOwnedFocusRef.current && !pendingRef.current) return;
      // Defer relatedTarget=null blur check so Chromium pre-removal blur keeps ownership once detached.
      const token = ++blurCheckSeqRef.current;
      blurPendingTargetRef.current = retry;
      queueMicrotask(() => {
        if (blurCheckSeqRef.current !== token) return;
        if (blurPendingTargetRef.current === retry) blurPendingTargetRef.current = null;
        clearOwnedIfMounted(retry);
      });
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.button !== 0 || event.pointerType === "touch") return;
      const retry = getRetry();
      const target = event.target as Node | null;
      if (target && retry?.contains(target)) { clearPendingBlur(); return; }
      if (retry !== null && document.activeElement === retry) return;
      retryOwnedFocusRef.current = false;
      if (pendingRef.current) movedAwayRef.current = true;
    };

    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [trackFocus, getRetry, clearPendingBlur, clearOwnedIfMounted]);

  useLayoutEffect(() => {
    const pendingBlur = blurPendingTargetRef.current;
    if (pendingBlur) { clearOwnedIfMounted(pendingBlur); if (!pendingBlur.isConnected || document.activeElement !== pendingBlur) blurPendingTargetRef.current = null; }
    if (prevKeyRef.current !== queryKey) {
      prevKeyRef.current = queryKey;
      pendingRef.current = movedAwayRef.current = retryOwnedFocusRef.current = false;
      inErrorCycleRef.current = isError;
      wasLoadingRef.current = isLoading;
      prevErrorRef.current = error;
      clearPendingBlur();
      return;
    }
    const wasLoading = wasLoadingRef.current;
    const prevError = prevErrorRef.current;
    wasLoadingRef.current = isLoading;
    prevErrorRef.current = error;
    if (isError) inErrorCycleRef.current = true;
    if (isLoading) return;

    const lost = isFocusLost(document.activeElement);
    if (!isError) {
      if (!inErrorCycleRef.current) return;
      inErrorCycleRef.current = false;
      const shouldRestore = (pendingRef.current || retryOwnedFocusRef.current) && !movedAwayRef.current;
      pendingRef.current = movedAwayRef.current = retryOwnedFocusRef.current = false;
      clearPendingBlur();
      if (!shouldRestore || !lost) return;
      const target = canFocusElement(primaryTargetRef.current)
        ? primaryTargetRef.current
        : canFocusElement(fallbackTargetRef.current) ? fallbackTargetRef.current : null;
      if (target) focusAndReveal(target);
      return;
    }
    const retry = getRetry();
    if (pendingRef.current && (wasLoading || error !== prevError)) {
      const moved = movedAwayRef.current;
      pendingRef.current = movedAwayRef.current = false;
      if (!moved && lost && canFocusElement(retry)) focusAndReveal(retry);
      return;
    }
    if (!pendingRef.current && retryOwnedFocusRef.current && !movedAwayRef.current && wasLoading && lost && canFocusElement(retry)) {
      focusAndReveal(retry);
    }
  }, [queryKey, isLoading, isError, error, primaryTargetRef, fallbackTargetRef, getRetry, clearPendingBlur, clearOwnedIfMounted]);

  const handleRetry = useCallback(() => {
    clearPendingBlur();
    const active = document.activeElement;
    const retry = getRetry();
    pendingRef.current = (retry !== null && active === retry) || isFocusLost(active);
    movedAwayRef.current = false;
    onRetryRef.current();
  }, [getRetry, clearPendingBlur]);

  return { errorHostRef, onRetry: handleRetry };
}
