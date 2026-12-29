import { useCallback, useLayoutEffect, useRef, type RefObject } from "react";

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
        dismissButtonRef.current.focus({ preventScroll: true });
      } else if (!companionOpen && canFocusButton(grantButtonRef.current)) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
      return;
    }

    if (action === "dismiss" && !companionOpen) {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (canFocusButton(grantButtonRef.current)) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
      return;
    }

    if (guideClosed && ownedFocusBeforeClose && isFocusDropped(active)) {
      if (canFocusButton(grantButtonRef.current)) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
    }
  }, [opening, companionOpen]);

  useLayoutEffect(() => {
    if (!companionOpen) return;
    const buttons = [grantButtonRef.current, dismissButtonRef.current].filter(
      (btn): btn is HTMLButtonElement => Boolean(btn),
    );
    const syncFromActive = () => {
      const active = document.activeElement;
      guideOwnedFocusRef.current = buttons.some((btn) => btn === active);
    };
    syncFromActive();
    const onFocus = () => {
      guideOwnedFocusRef.current = true;
    };
    const onBlur = (event: FocusEvent) => {
      const target = event.currentTarget as HTMLButtonElement;
      if (!target.isConnected || document.activeElement === target) return;
      const next = event.relatedTarget;
      if (next instanceof Node && buttons.some((btn) => btn === next)) return;
      guideOwnedFocusRef.current = false;
    };
    for (const btn of buttons) {
      btn.addEventListener("focus", onFocus);
      btn.addEventListener("blur", onBlur);
    }
    return () => {
      for (const btn of buttons) {
        btn.removeEventListener("focus", onFocus);
        btn.removeEventListener("blur", onBlur);
      }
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
