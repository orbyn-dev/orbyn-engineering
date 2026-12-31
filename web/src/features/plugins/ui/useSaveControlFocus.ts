import { useEffect, useLayoutEffect, useRef } from "react";

const isFocusDropped = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

const canFocus = (el: HTMLElement | null | undefined): el is HTMLElement =>
  Boolean(el && el.isConnected && !el.matches(":disabled"));

/**
 * Keeps keyboard focus on the control that triggered a save through pending and settled states,
 * unless the user deliberately moved focus away (keyboard traversal, pointer press outside, or window blur).
 */
export function useSaveControlFocus(pending: boolean) {
  const targetRef = useRef<HTMLElement | null>(null);
  const deliberateMoveRef = useRef(false);
  const winBlurredRef = useRef(false);
  const wasPendingRef = useRef(pending);

  const beginPending = (target: HTMLElement | null) => {
    targetRef.current = target;
    deliberateMoveRef.current = false;
    winBlurredRef.current = false;
  };

  useEffect(() => {
    if (!pending) return;
    winBlurredRef.current = false;

    const onWindowBlur = () => {
      winBlurredRef.current = true;
    };
    const onWindowFocus = () => {
      winBlurredRef.current = false;
    };
    const onFocusIn = (event: FocusEvent) => {
      winBlurredRef.current = false;
      const target = targetRef.current;
      const node = event.target instanceof Node ? event.target : null;
      if (!target || !node) return;
      if (node !== target && !target.contains(node)) {
        deliberateMoveRef.current = true;
      }
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = targetRef.current;
      const node = event.target instanceof Node ? event.target : null;
      if (!target || !node) return;
      if (target.contains(node)) return;
      if (event.target instanceof Element && event.target.closest("[data-popover-root], [data-menu-root]")) return;
      deliberateMoveRef.current = true;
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
  }, [pending]);

  useLayoutEffect(() => {
    const wasPending = wasPendingRef.current;
    wasPendingRef.current = pending;
    const target = targetRef.current;
    if (!target) return;

    if (pending) {
      if (!deliberateMoveRef.current && !winBlurredRef.current && isFocusDropped(document.activeElement) && canFocus(target)) {
        target.focus({ preventScroll: true });
      }
      return;
    }

    if (!wasPending) return;
    const moved = deliberateMoveRef.current || winBlurredRef.current;
    targetRef.current = null;
    deliberateMoveRef.current = false;
    if (!moved && isFocusDropped(document.activeElement) && canFocus(target)) {
      target.focus({ preventScroll: true });
    }
  }, [pending]);

  return { beginPending };
}
