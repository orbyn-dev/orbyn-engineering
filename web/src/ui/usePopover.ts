import { useCallback, useEffect, useId, useInsertionEffect, useLayoutEffect, useMemo, useRef, type RefObject } from "react";
import { captureFocusReturn, moveFocus, tabbables, watchOverlay, type CloseCause, type FocusReturn, type PopoverKind } from "./focusReturn";

export interface ViewportBounds {
  /** Active root CSS `zoom` factor (`1` when unscaled). */
  scale: number;
  /** Visible viewport width in local (pre-zoom) CSS pixels. */
  width: number;
  /** Visible viewport height in local (pre-zoom) CSS pixels. */
  height: number;
}

/**
 * Visible viewport size in the local CSS pixel space of `position: fixed` overlays under root `zoom`.
 * `getBoundingClientRect()` and pointer events report unzoomed viewport pixels, while `style.left`,
 * `style.top`, `offsetWidth`, and `offsetHeight` operate in local pixels (`viewportPx / scale`).
 */
export function viewportBounds(root: HTMLElement | null = document.documentElement): ViewportBounds {
  const raw =
    root?.style.getPropertyValue("zoom").trim() ||
    (root ? getComputedStyle(root).getPropertyValue("zoom").trim() : "");
  const parsed =
    !raw || raw === "normal"
      ? 1
      : raw.endsWith("%")
        ? Number.parseFloat(raw) / 100
        : Number.parseFloat(raw);
  const scale = Number.isFinite(parsed) && parsed > 0 ? parsed : 1;
  return {
    scale,
    width: window.innerWidth / scale,
    height: window.innerHeight / scale,
  };
}

/** Active popover and portal-owner roots keyed by hook id, so nested-owner walks avoid document.querySelector. */
const popoverRoots = new Map<string, HTMLElement>();

function ownedByRoot(rootId: string, start: HTMLElement | null): boolean {
  let node = start;
  for (let depth = 0; node && depth < 8; depth += 1) {
    if (node.dataset.popoverRoot === rootId || node.dataset.portalOwner === rootId) return true;
    const owner = node.dataset.popoverOwner;
    if (!owner) return false;
    if (owner === rootId) return true;
    const known = popoverRoots.get(owner);
    node = known?.isConnected && (known.dataset.popoverRoot === owner || known.dataset.portalOwner === owner)
      ? known
      : document.querySelector<HTMLElement>(`[data-popover-root="${CSS.escape(owner)}"], [data-portal-owner="${CSS.escape(owner)}"]`);
  }
  return false;
}

function releasePortalOwner(id: string, el: HTMLElement | null) {
  if (el?.getAttribute("data-portal-owner") === id) el.removeAttribute("data-portal-owner");
  if (popoverRoots.get(id) === el) popoverRoots.delete(id);
}

/** Registers a non-popover overlay container (such as a mobile sheet) as an owner for nested portalled popovers. */
export function usePortalOwner(root: RefObject<HTMLElement | null>, active: boolean): string {
  const id = useId();
  const markedRoot = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const element = active ? root.current : null;
    if (markedRoot.current !== element) {
      releasePortalOwner(id, markedRoot.current);
      markedRoot.current = element;
    }
    if (!element) { popoverRoots.delete(id); return; }
    popoverRoots.set(id, element);
    if (element.getAttribute("data-portal-owner") !== id) element.setAttribute("data-portal-owner", id);
  });
  useLayoutEffect(() => () => { releasePortalOwner(id, markedRoot.current); markedRoot.current = null; }, [id]);
  return id;
}

/** True when `target` is inside a portalled popover owned (directly or transitively) by `ownerId`. */
export function isOwnedPopoverTarget(ownerId: string, target: EventTarget | null): boolean {
  return target instanceof Element && ownedByRoot(ownerId, target.closest<HTMLElement>("[data-popover-root]"));
}

/** True when any live portalled popover owned (directly or transitively) by `ownerId` is currently open. */
export function hasOpenOwnedPopover(ownerId: string): boolean {
  for (const [entryId, el] of popoverRoots) {
    if (entryId !== ownerId && el.isConnected && !el.matches("[data-closing], [inert]") &&
      el.hasAttribute("data-popover-root") && ownedByRoot(ownerId, el)) return true;
  }
  return false;
}

export interface PopoverStop {
  /** The stop's element. */
  root: RefObject<HTMLElement | null>;
  /** Puts focus on the stop's one target (its selected rail button, its search field). */
  focus(): void;
}

export interface PopoverOptions {
  /** How Tab behaves: see `PopoverKind`. */
  kind: PopoverKind;
  /** The popover's own element. */
  root: RefObject<HTMLElement | null>;
  /** The button that opens it. Without one, the element that had focus when it opened. */
  trigger?(): HTMLElement | null | undefined;
  /** False while it is closed, for a popover that stays mounted. */
  active?: boolean;
  /** Set by `Presence` while it fades out: it listens to nothing. */
  closing?: boolean;
  /**
   * A popover of several stops (a rail and a list, say), in Tab order. Each stop is one place: Tab
   * goes to the next stop's `focus()`, Shift+Tab to the previous one's. Tab past the last stop and
   * Shift+Tab before the first close it by the usual rule. Focus in no stop follows `kind`.
   */
  stops?: readonly PopoverStop[] | (() => readonly PopoverStop[]);
  /** Hides it. Focus has already moved; this runs once per opening. */
  onClose(): void;
  /** What a window or viewport resize does. By default the popover closes and returns focus; an owner that
   * re-anchors its own panel on resize passes "keep". */
  resize?: "dismiss" | "keep";
  /** Reset the movement baseline only when the owner repositions for a changed trigger label. */
  triggerLabel?: string;
}

/**
 * The shared close and focus rule for a popover that is not a `Menu`: Escape, Tab, Shift+Tab, a
 * real user action outside and a route change. See `focusReturn.ts` for where focus goes.
 * Returns `dismiss`, for closing from inside (choosing something) with the same focus rule.
 */
export function usePopover({ kind, root, trigger, active = true, closing, stops, onClose, resize = "dismiss", triggerLabel }: PopoverOptions) {
  const state = useRef<{ focusReturn: FocusReturn | null; moved: boolean }>({ focusReturn: null, moved: false });
  const id = useId();
  const markedRoot = useRef<HTMLElement | null>(null);
  const latest = useRef({ active, closing, onClose, stops, trigger, kind });
  latest.current = { active, closing, onClose, stops, trigger, kind };

  const preOpenTrigger = useRef<HTMLElement | null>(null);
  const openTrigger = useRef<HTMLElement | null>(null);

  // Snapshot the pre-open activeElement before DOM mutations / autoFocus / child layout effects.
  useInsertionEffect(() => {
    if (!active) {
      preOpenTrigger.current = null;
      openTrigger.current = null;
    } else if (!state.current.focusReturn) {
      const activeEl = document.activeElement;
      preOpenTrigger.current =
        activeEl instanceof HTMLElement &&
        activeEl !== document.body &&
        !activeEl.closest("[data-menu-root], [data-popover-root]")
          ? activeEl
          : null;
      openTrigger.current = latest.current.trigger?.() ?? preOpenTrigger.current;
    }
  }, [active]);

  // Capture focus return in layout effect rather than during render to avoid render-phase DOM reads.
  useLayoutEffect(() => {
    if (!active) {
      state.current = { focusReturn: null, moved: false };
    } else if (!state.current.focusReturn) {
      const preOpen = preOpenTrigger.current;
      preOpenTrigger.current = null;
      const anchor = latest.current.trigger?.();
      // A nested picker can open during its parent's entrance. Settle just the
      // positioning transitions before either the observer or picker measures it.
      const owner = anchor?.closest<HTMLElement>("[data-popover-root]");
      if (owner?.matches("[data-popover-entrance]:not([data-closing])")) {
        for (const motion of owner.getAnimations?.() ?? []) {
          if ("transitionProperty" in motion && (motion.transitionProperty === "scale" || motion.transitionProperty === "translate")) {
            motion.finish();
          }
        }
      }
      state.current.focusReturn = captureFocusReturn(anchor ?? undefined, preOpen);
    }
  }, [active]);

  const dismiss = useCallback((cause: CloseCause, target?: EventTarget | null) => {
    const current = state.current;
    const { active: isActive, closing: isClosing, onClose: close, trigger: getTrigger } = latest.current;
    if (!isActive || isClosing || current.moved) return;
    const focusReturn =
      current.focusReturn ??
      (current.focusReturn = captureFocusReturn(getTrigger?.() ?? undefined, preOpenTrigger.current));
    current.moved = true;
    // Do not cancel `afterOutsideClick` on popover unmount: non-Presence callers unmount
    // synchronously inside `close()` while the trigger stays connected and expects focus return.
    // A nested picker returns to its field in the still-open parent. The page-level
    // fallback intentionally skips all popovers, including that parent.
    const trigger = getTrigger?.();
    const owner = markedRoot.current?.dataset.popoverOwner;
    if (
      (cause === "select" || cause === "escape") && owner && trigger && popoverRoots.get(owner)?.contains(trigger) &&
      !trigger.closest("[inert], [hidden], [data-closing]")
    ) {
      trigger.focus();
      if (document.activeElement === trigger) return close();
    }
    moveFocus(focusReturn, cause, target);
    close();
  }, []);

  // Keep markers across ordinary renders: a nested portal reads its ancestor's marker during layout.
  useLayoutEffect(() => {
    const element = active ? root.current : null;
    const previous = markedRoot.current;
    if (previous !== element) {
      if (previous?.getAttribute("data-popover-root") === id) {
        previous.removeAttribute("data-popover-root");
        previous.removeAttribute("data-popover-owner");
      }
      if (popoverRoots.get(id) === previous) popoverRoots.delete(id);
      markedRoot.current = element;
    }
    if (!element) {
      popoverRoots.delete(id);
      return;
    }
    popoverRoots.set(id, element);
    if (element.getAttribute("data-popover-root") !== id) {
      element.setAttribute("data-popover-root", id);
    }
    // A popover opened from inside another overlay (popover or sheet) names it, so only that one counts as inside it.
    const ownerElement = latest.current.trigger?.()?.closest<HTMLElement>("[data-popover-root], [data-portal-owner]");
    const owner = ownerElement?.dataset.popoverRoot ?? ownerElement?.dataset.portalOwner;
    if (owner) {
      if (element.getAttribute("data-popover-owner") !== owner) {
        element.setAttribute("data-popover-owner", owner);
      }
    } else if (element.hasAttribute("data-popover-owner")) {
      element.removeAttribute("data-popover-owner");
    }
  });

  // Cleanup belongs to this hook's lifetime, not each render, and only releases markers it still owns.
  useLayoutEffect(() => () => {
    const element = markedRoot.current;
    if (element?.getAttribute("data-popover-root") === id) {
      element.removeAttribute("data-popover-root");
      element.removeAttribute("data-popover-owner");
    }
    if (popoverRoots.get(id) === element) popoverRoots.delete(id);
    markedRoot.current = null;
  }, [id]);

  useEffect(() => {
    if (!active || closing) return;
    const inRoot = (target: EventTarget | null) => target instanceof Node && !!root.current?.contains(target);
    const inTrigger = (target: EventTarget | null) => target instanceof Node && !!latest.current.trigger?.()?.contains(target);
    const onKeyDown = (event: KeyboardEvent) => {
      const { stops: configuredStops, kind: mode } = latest.current;
      const close = dismiss;
      const target = event.target;
      const element = root.current;
      // Focus nowhere (its field was disabled under it) still lets Escape close it.
      const nowhere = target === document.body || target === document.documentElement || target === document;
      if (!element || event.defaultPrevented || !(inRoot(target) || inTrigger(target) || (nowhere && event.key === "Escape"))) return;
      const stopEvent = () => {
        event.preventDefault();
        event.stopPropagation();
      };
      if (event.key === "Escape") {
        stopEvent();
        close("escape");
        return;
      }
      if (event.key !== "Tab") return;
      const stops = typeof configuredStops === "function" ? configuredStops() : configuredStops;
      const index = stops?.findIndex((entry) => target instanceof Node && !!entry.root.current?.contains(target)) ?? -1;
      if (stops && index >= 0) {
        const next = stops[index + (event.shiftKey ? -1 : 1)];
        stopEvent();
        if (next) next.focus();
        else close(event.shiftKey ? "shiftTab" : "tab");
        return;
      }
      if (mode !== "fields") {
        stopEvent();
        close(event.shiftKey ? "shiftTab" : "tab");
        return;
      }
      const fields = tabbables(element);
      const onTrigger = inTrigger(target) && !inRoot(target);
      const at = target instanceof HTMLElement ? fields.indexOf(target) : -1;
      if (event.shiftKey) {
        if (onTrigger) {
          stopEvent();
          close("shiftTab");
        } else if (at <= 0) {
          // On the first field, or on the popover itself: back to the trigger, still open.
          stopEvent();
          if (!state.current.focusReturn?.toTrigger()) close("shiftTab");
        }
      } else if (onTrigger || at === -1) {
        // From the trigger into the popover, wherever it sits in the page.
        stopEvent();
        if (fields[0]) fields[0].focus();
        else close("tab");
      } else if (at === fields.length - 1) {
        stopEvent();
        close("tab");
      }
    };
    // A menu, or a popover opened from inside this one, is a portal: pressing in it is not leaving.
    const inMenu = (target: EventTarget | null) => {
      if (!(target instanceof Element)) return false;
      if (target.closest("[data-menu-root]")) return true;
      let popover = target.closest<HTMLElement>("[data-popover-root]");
      for (let depth = 0; popover && depth < 8; depth += 1) {
        if (popover.dataset.popoverRoot === id) return true;
        const owner = popover.dataset.popoverOwner;
        if (!owner) return false;
        const known = popoverRoots.get(owner);
        popover =
          known?.isConnected && known.dataset.popoverRoot === owner
            ? known
            : document.querySelector<HTMLElement>(`[data-popover-root="${CSS.escape(owner)}"]`);
      }
      return false;
    };
    return watchOverlay({
      inside: (target) => inRoot(target) || inTrigger(target) || inMenu(target),
      onOutside: (cause, target) => dismiss(cause, target),
      onKeyDown,
    });
  }, [active, closing, dismiss, root, id]);

  // A window or viewport resize can strand the panel away from its trigger. The owners that follow
  // their own anchor opt out; the rest close cleanly and return focus where Escape would.
  useLayoutEffect(() => {
    if (!active || closing || resize === "keep") return;
    const anchor = openTrigger.current ?? latest.current.trigger?.() ?? null;
    const initial = anchor?.getBoundingClientRect();
    const dismissMoved = () => dismiss("escape");
    const viewport = window.visualViewport;
    window.addEventListener("resize", dismissMoved);
    viewport?.addEventListener("resize", dismissMoved);
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => {
      if (!initial || !anchor) return;
      const rect = anchor.getBoundingClientRect();
      if (!anchor.isConnected || rect.left !== initial.left || rect.top !== initial.top ||
          rect.width !== initial.width || rect.height !== initial.height) dismissMoved();
    });
    for (let node: Element | null = anchor; node && node !== document.body; node = node.parentElement) observer?.observe(node);
    return () => {
      window.removeEventListener("resize", dismissMoved);
      viewport?.removeEventListener("resize", dismissMoved);
      observer?.disconnect();
    };
  }, [active, closing, dismiss, resize, triggerLabel]);

  // Closed from outside (the trigger toggling it): the same as Escape, unless focus moved on already.
  useLayoutEffect(() => {
    const current = state.current;
    if (!closing || current.moved || !current.focusReturn) return;
    current.moved = true;
    const focused = document.activeElement;
    if (!focused || focused === document.body || focused.closest("[data-popover-root], [data-closing]")) current.focusReturn.restore();
  }, [closing]);

  return useMemo(() => ({ dismiss }), [dismiss]);
}
