import {
  useCallback,
  useEffect,
  useRef,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";

/**
 * Defers blur-triggered validation while a primary pointer press is in flight so
 * rendering or wrapping an error message cannot shift a control under the
 * held pointer before pointerup/click fires.
 */
export function useDeferredPointerBlur(onCommitBlur: () => void) {
  const pointerPressRef = useRef(false);
  const pendingBlurRef = useRef(false);
  const releaseTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const onCommitRef = useRef(onCommitBlur);
  onCommitRef.current = onCommitBlur;

  const clearReleaseTimer = useCallback(() => {
    if (releaseTimerRef.current !== undefined) {
      clearTimeout(releaseTimerRef.current);
      releaseTimerRef.current = undefined;
    }
  }, []);

  const flush = useCallback(() => {
    clearReleaseTimer();
    pointerPressRef.current = false;
    if (!pendingBlurRef.current) return;
    pendingBlurRef.current = false;
    onCommitRef.current();
  }, [clearReleaseTimer]);

  const scheduleFallbackFlush = useCallback(
    (delayMs = 0) => {
      clearReleaseTimer();
      releaseTimerRef.current = setTimeout(() => {
        releaseTimerRef.current = undefined;
        flush();
      }, delayMs);
    },
    [clearReleaseTimer, flush],
  );

  useEffect(() => {
    const onMouseUp = () => {
      if (pointerPressRef.current || pendingBlurRef.current) {
        scheduleFallbackFlush(0);
      }
    };
    const onPointerUp = (event: PointerEvent) => {
      if (!pointerPressRef.current && !pendingBlurRef.current) return;
      // On touch, compatibility mousedown/blur fires after pointerup, so give it a brief fallback window.
      scheduleFallbackFlush(event.pointerType === "touch" ? 500 : 0);
    };
    const flushIfActive = () => {
      if (pointerPressRef.current || pendingBlurRef.current) flush();
    };
    window.addEventListener("mouseup", onMouseUp, true);
    window.addEventListener("pointerup", onPointerUp, true);
    window.addEventListener("pointercancel", flushIfActive, true);
    window.addEventListener("contextmenu", flushIfActive, true);
    window.addEventListener("dragend", flushIfActive, true);
    window.addEventListener("blur", flushIfActive);
    return () => {
      clearReleaseTimer();
      window.removeEventListener("mouseup", onMouseUp, true);
      window.removeEventListener("pointerup", onPointerUp, true);
      window.removeEventListener("pointercancel", flushIfActive, true);
      window.removeEventListener("contextmenu", flushIfActive, true);
      window.removeEventListener("dragend", flushIfActive, true);
      window.removeEventListener("blur", flushIfActive);
    };
  }, [clearReleaseTimer, flush, scheduleFallbackFlush]);

  const beginPointerPress = useCallback(
    (event: ReactPointerEvent | ReactMouseEvent) => {
      if (event.button !== 0) return;
      clearReleaseTimer();
      pointerPressRef.current = true;
    },
    [clearReleaseTimer],
  );

  const onKeyDownCapture = useCallback(
    (event: ReactKeyboardEvent) => {
      if (event.key === "Tab") flush();
    },
    [flush],
  );

  const onBlur = useCallback(() => {
    if (pointerPressRef.current) {
      pendingBlurRef.current = true;
      return;
    }
    onCommitRef.current();
  }, []);

  return {
    onBlur,
    dialogProps: {
      onPointerDownCapture: beginPointerPress,
      onMouseDownCapture: beginPointerPress,
      onKeyDownCapture,
      onClickCapture: flush,
    },
  };
}
