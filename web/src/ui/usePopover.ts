import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, type RefObject } from "react";
import { captureFocusReturn, moveFocus, tabbables, watchOutside, type CloseCause, type FocusReturn, type PopoverKind } from "./focusReturn";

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
  stops?: readonly PopoverStop[];
  /** Hides it. Focus has already moved; this runs once per opening. */
  onClose(): void;
}

/**
 * The shared close and focus rule for a popover that is not a `Menu`: Escape, Tab, Shift+Tab, a
 * real user action outside and a route change. See `focusReturn.ts` for where focus goes.
 * Returns `dismiss`, for closing from inside (choosing something) with the same focus rule.
 */
export function usePopover({ kind, root, trigger, active = true, closing, stops, onClose }: PopoverOptions) {
  const state = useRef<{ focusReturn: FocusReturn | null; moved: boolean }>({ focusReturn: null, moved: false });
  const id = useId();
  const markedRoot = useRef<HTMLElement | null>(null);
  // Taken as it opens, while rendering, before anything inside takes focus.
  if (!active) state.current = { focusReturn: null, moved: false };
  else if (!state.current.focusReturn) state.current.focusReturn = captureFocusReturn(trigger?.() ?? undefined);

  const latest = useRef({ active, closing, onClose, stops, trigger, kind });
  latest.current = { active, closing, onClose, stops, trigger, kind };

  const dismiss = useCallback((cause: CloseCause, target?: EventTarget | null) => {
    const current = state.current;
    const { active: isActive, closing: isClosing, onClose: close } = latest.current;
    if (!isActive || isClosing || current.moved || !current.focusReturn) return;
    current.moved = true;
    // Do not cancel `afterOutsideClick` on popover unmount: non-Presence callers unmount
    // synchronously inside `close()` while the trigger stays connected and expects focus return.
    moveFocus(current.focusReturn, cause, target);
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
      markedRoot.current = element;
    }
    if (!element) return;
    if (element.getAttribute("data-popover-root") !== id) {
      element.setAttribute("data-popover-root", id);
    }
    // A popover opened from inside another names it, so only that one counts as inside it.
    const owner = latest.current.trigger?.()?.closest<HTMLElement>("[data-popover-root]")?.dataset.popoverRoot;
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
    markedRoot.current = null;
  }, [id]);

  useEffect(() => {
    if (!active || closing) return;
    const inRoot = (target: EventTarget | null) => target instanceof Node && !!root.current?.contains(target);
    const inTrigger = (target: EventTarget | null) => target instanceof Node && !!latest.current.trigger?.()?.contains(target);
    const onKeyDown = (event: KeyboardEvent) => {
      const { stops, kind: mode } = latest.current;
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
    document.addEventListener("keydown", onKeyDown, true);
    // A menu, or a popover opened from inside this one, is a portal: pressing in it is not leaving.
    const inMenu = (target: EventTarget | null) => {
      if (!(target instanceof Element)) return false;
      if (target.closest("[data-menu-root]")) return true;
      let popover = target.closest<HTMLElement>("[data-popover-root]");
      for (let depth = 0; popover && depth < 8; depth += 1) {
        if (popover.dataset.popoverRoot === id) return true;
        const owner = popover.dataset.popoverOwner;
        popover = owner ? document.querySelector<HTMLElement>(`[data-popover-root="${CSS.escape(owner)}"]`) : null;
      }
      return false;
    };
    const stop = watchOutside(
      (target) => inRoot(target) || inTrigger(target) || inMenu(target),
      (cause, target) => dismiss(cause, target),
    );
    return () => {
      stop();
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [active, closing, dismiss, root, id]);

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
