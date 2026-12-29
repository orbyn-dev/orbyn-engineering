import { useLayoutEffect, useRef, type RefObject } from "react";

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

/**
 * Keeps keyboard focus anchored on the Computer Use grant guide controls across
 * async open/dismiss transitions and unexpected companion closures (such as
 * first- or second-step TCC errors unmounting "Dismiss guide"), without stealing
 * focus when the user deliberately moves elsewhere.
 */
export function useTccGuideFocus({
  opening,
  companionOpen,
}: UseTccGuideFocusOptions): UseTccGuideFocusResult {
  const grantButtonRef = useRef<HTMLButtonElement>(null);
  const dismissButtonRef = useRef<HTMLButtonElement>(null);
  const pendingGuideActionRef = useRef<"open" | "dismiss" | null>(null);
  const prevCompanionOpenRef = useRef(companionOpen);
  const closingGuideOwnedFocusRef = useRef(false);

  if (prevCompanionOpenRef.current && !companionOpen) {
    const active = typeof document !== "undefined" ? document.activeElement : null;
    closingGuideOwnedFocusRef.current = Boolean(
      active && (active === grantButtonRef.current || active === dismissButtonRef.current),
    );
  } else if (companionOpen) {
    closingGuideOwnedFocusRef.current = false;
  }

  useLayoutEffect(() => {
    prevCompanionOpenRef.current = companionOpen;
    const closingOwnedFocus = closingGuideOwnedFocusRef.current;
    closingGuideOwnedFocusRef.current = false;

    const action = pendingGuideActionRef.current;
    if (action && opening) return;

    const active = document.activeElement;
    const activeIsGuideButton =
      active === grantButtonRef.current || active === dismissButtonRef.current;
    const focusDropped = isFocusDropped(active) || activeIsGuideButton;

    if (action === "open") {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (companionOpen && dismissButtonRef.current?.isConnected && !dismissButtonRef.current.disabled) {
        dismissButtonRef.current.focus({ preventScroll: true });
      } else if (
        !companionOpen &&
        grantButtonRef.current?.isConnected &&
        !grantButtonRef.current.disabled
      ) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
      return;
    }

    if (action === "dismiss" && !companionOpen) {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (grantButtonRef.current?.isConnected && !grantButtonRef.current.disabled) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
      return;
    }

    if (closingOwnedFocus && !companionOpen && isFocusDropped(active)) {
      if (grantButtonRef.current?.isConnected && !grantButtonRef.current.disabled) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
    }
  }, [opening, companionOpen]);

  return {
    grantButtonRef,
    dismissButtonRef,
    markOpenPending: () => {
      pendingGuideActionRef.current = "open";
    },
    markDismissPending: () => {
      pendingGuideActionRef.current = "dismiss";
    },
    clearPendingAction: () => {
      pendingGuideActionRef.current = null;
    },
  };
}
