import { useCallback, useLayoutEffect, useRef } from "react";
import { isLostFocus } from "./comparisonDraft";

function canFocusButton(button: HTMLButtonElement | null): button is HTMLButtonElement {
  return Boolean(button && button.isConnected && !button.disabled && !button.closest("[inert], [hidden]"));
}

/**
 * Preserves focus on the comparison submit button across disabled/pending transitions
 * (including Chromium's synchronous blur when `disabled = true`), without stealing focus
 * when the user moves focus elsewhere or clicks non-focusable dialog content.
 */
export function useSubmitButtonFocus(disabled: boolean, present: boolean) {
  const buttonRef = useRef<HTMLButtonElement>(null);
  const activatedRef = useRef(false);
  const startedWithFocusRef = useRef(false);
  const ownedFocusRef = useRef(false);
  const restoreFocusRef = useRef(false);
  const prevDisabledRef = useRef(disabled);
  const blurSeqRef = useRef(0);
  const windowBlurredRef = useRef(false);

  useLayoutEffect(() => {
    const button = present ? buttonRef.current : null;
    if (!button) {
      ownedFocusRef.current = false;
      restoreFocusRef.current = false;
      startedWithFocusRef.current = false;
      windowBlurredRef.current = false;
      return;
    }

    let disposed = false;
    windowBlurredRef.current = false;
    ownedFocusRef.current = document.activeElement === button;

    const invalidateBlur = () => {
      blurSeqRef.current += 1;
    };
    const onWindowBlur = () => {
      windowBlurredRef.current = true;
    };
    const onWindowFocus = () => {
      windowBlurredRef.current = false;
    };
    const onFocus = () => {
      windowBlurredRef.current = false;
      invalidateBlur();
      ownedFocusRef.current = true;
    };
    const onBlur = (event: FocusEvent) => {
      const target = event.currentTarget as HTMLButtonElement;
      const next = event.relatedTarget;
      if (next instanceof Node) {
        if (next === target) return;
        invalidateBlur();
        ownedFocusRef.current = false;
        return;
      }
      if (!target.isConnected || target.disabled || windowBlurredRef.current || document.activeElement === target) return;
      if (!ownedFocusRef.current) return;
      // Chromium fires synchronous blur with relatedTarget=null when disabling a focused button.
      // Defer via microtask so disabled/unmount blur preserves ownership for useLayoutEffect.
      const token = ++blurSeqRef.current;
      queueMicrotask(() => {
        if (disposed || blurSeqRef.current !== token) return;
        if (target.isConnected && !target.disabled && !windowBlurredRef.current && document.activeElement !== target) {
          ownedFocusRef.current = false;
        }
      });
    };
    const onDocumentFocusIn = (event: FocusEvent) => {
      windowBlurredRef.current = false;
      invalidateBlur();
      const target = event.target;
      if (target === button) {
        ownedFocusRef.current = true;
        return;
      }
      if (target instanceof Element && isLostFocus(target, button)) return;
      ownedFocusRef.current = false;
      restoreFocusRef.current = false;
    };
    const onDocumentPointerDown = (event: PointerEvent) => {
      if (!event.isPrimary || event.button !== 0 || event.pointerType === "touch") return;
      const target = event.target;
      if (target instanceof Node && button.contains(target)) return;
      if (document.activeElement !== button) {
        invalidateBlur();
        ownedFocusRef.current = false;
        restoreFocusRef.current = false;
      }
    };

    button.addEventListener("focus", onFocus);
    button.addEventListener("blur", onBlur);
    document.addEventListener("focusin", onDocumentFocusIn, true);
    document.addEventListener("pointerdown", onDocumentPointerDown, true);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    return () => {
      disposed = true;
      invalidateBlur();
      button.removeEventListener("focus", onFocus);
      button.removeEventListener("blur", onBlur);
      document.removeEventListener("focusin", onDocumentFocusIn, true);
      document.removeEventListener("pointerdown", onDocumentPointerDown, true);
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
    };
  }, [present]);

  useLayoutEffect(() => {
    const wasDisabled = prevDisabledRef.current;
    prevDisabledRef.current = disabled;
    const button = present ? buttonRef.current : null;
    if (!button) {
      startedWithFocusRef.current = false;
      return;
    }
    if (!wasDisabled && disabled) {
      if (startedWithFocusRef.current || ownedFocusRef.current || document.activeElement === button) {
        restoreFocusRef.current = true;
      }
      startedWithFocusRef.current = false;
    } else if (wasDisabled && !disabled && restoreFocusRef.current) {
      restoreFocusRef.current = false;
      if (isLostFocus(document.activeElement, button) && canFocusButton(button)) {
        button.focus({ preventScroll: true });
      }
    } else {
      startedWithFocusRef.current = false;
    }
  }, [disabled, present]);

  const markActivated = useCallback(() => {
    activatedRef.current = true;
    queueMicrotask(() => {
      activatedRef.current = false;
    });
  }, []);

  const markSubmissionStarted = useCallback(() => {
    const activatedByButton = activatedRef.current;
    activatedRef.current = false;
    startedWithFocusRef.current =
      activatedByButton || ownedFocusRef.current || document.activeElement === buttonRef.current;
  }, []);

  return { buttonRef, markActivated, markSubmissionStarted };
}
