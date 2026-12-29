/**
 * Where focus goes when a menu or popover closes, in one place for every one of them.
 *
 * - A trigger-button menu returns to its button. With no trigger (a context menu, a shortcut)
 *   it returns to the element that had focus when it opened; for a context menu that is the
 *   right-clicked element or its nearest focusable ancestor, such as the row.
 * - If that element is gone or hidden: its neighbour, then the list around it, then the main
 *   region. Never `document.body`, and never the menu that is leaving.
 * - By cause: Escape and choosing an item return to that element (an action that opens a dialog
 *   or navigates takes focus itself afterwards). A pointer press outside leaves focus where it
 *   landed, unless the target cannot take focus. Tab moves to the next element after the trigger
 *   and Shift+Tab to the one before it. A key pressed outside, or a route change, closes without
 *   moving focus. A window blur or a programmatic focus change closes nothing: only a real user
 *   action outside does.
 * - A chain (a submenu, or a menu opened from a menu) is one surface: Escape or ArrowLeft in the
 *   child closes the child and focuses the item that opened it; choosing in the child closes the
 *   chain and returns to the root trigger.
 * - Kinds of popover: "menu" and "readonly" close on Tab and Shift+Tab; "fields" lets Tab walk its
 *   fields, closes after the last, and Shift+Tab from the first goes to the trigger (still open).
 *
 * Focus moves when the close starts, before the exit fade, so the callers do it in the event
 * handler that closes. Nothing is announced.
 */

const FOCUSABLE =
  'a[href], button, input:not([type="hidden"]), select, textarea, summary, [tabindex], [contenteditable=""], [contenteditable="true"]';
const LIST = '[role="list"], [role="listbox"], [role="tree"], [role="grid"], ul, ol';
const ROW = 'li, [role="listitem"], [role="row"], [role="option"], [role="treeitem"]';
const MAIN = 'main, [role="main"]';

export type CloseCause = "escape" | "select" | "outside" | "tab" | "shiftTab" | "away";

/** How a popover treats Tab: a menu or read-only card closes on it, one with fields walks them. */
export type PopoverKind = "menu" | "fields" | "readonly";

/** Rendered, enabled and not hidden: inside a popover too. */
const visible = (element: Element | null | undefined): element is HTMLElement => {
  if (!element || !element.isConnected || !(element instanceof HTMLElement)) return false;
  if (element.closest("[inert], [hidden]")) return false;
  if (element.matches(":disabled")) return false;
  const style = getComputedStyle(element);
  if (style.display === "none" || style.visibility === "hidden") return false;
  // A display:contents row has no box of its own but can still contain a focus target.
  if (element.checkVisibility && style.display !== "contents") return element.checkVisibility();
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    if (getComputedStyle(parent).display === "none") return false;
  }
  return true;
};

/** Where focus may return to: visible, and not inside a menu or popover that is open or leaving. */
const usable = (element: Element | null | undefined): element is HTMLElement =>
  visible(element) && !element.closest("[data-closing], [data-menu-root], [data-popover-root]");

/** The tab-order elements inside a popover, in page order. */
export const tabbables = (scope: ParentNode): HTMLElement[] =>
  [...scope.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((element) => element.tabIndex >= 0 && visible(element));

const focusable = (element: HTMLElement) => element.matches(FOCUSABLE) && element.tabIndex >= -1;

/** The element itself if it takes focus, else the first descendant that does. */
const focusIn = (element: HTMLElement): HTMLElement | null => {
  if (focusable(element)) return element;
  return [...element.querySelectorAll<HTMLElement>(FOCUSABLE)].find(usable) ?? null;
};

/** A container takes focus programmatically only: tabindex -1 keeps it out of the tab order. */
const focusContainer = (element: HTMLElement | null): boolean => {
  if (!usable(element)) return false;
  if (!element.hasAttribute("tabindex") && !focusable(element)) element.tabIndex = -1;
  element.focus();
  return document.activeElement === element;
};

const tryFocus = (element: HTMLElement | null | undefined): boolean => {
  if (!usable(element)) return false;
  const target = focusIn(element);
  if (!target || !usable(target)) return false;
  target.focus();
  return document.activeElement === target;
};

export interface FocusReturn {
  /** Rule 1: the saved element, else a neighbour, the list, the main region. */
  restore(): void;
  /** Tab: the next tabbable element after the saved one. */
  afterTrigger(): void;
  /** Shift+Tab: the tabbable element before the saved one. */
  beforeTrigger(): void;
  /** The saved element itself, when it can take focus. */
  toTrigger(): boolean;
  /** Pointer press outside: leave focus where the click landed unless that target takes none. Returns a cancel handle. */
  afterOutsideClick(target: EventTarget | null): () => void;
}

let pendingOutsideTimer: ReturnType<typeof setTimeout> | undefined;

const cancelPendingOutside = () => {
  if (pendingOutsideTimer !== undefined) {
    clearTimeout(pendingOutsideTimer);
    pendingOutsideTimer = undefined;
  }
};

const weak = (element: Element | null | undefined): WeakRef<HTMLElement> | null =>
  element instanceof HTMLElement ? new WeakRef(element) : null;

const deref = (ref: WeakRef<HTMLElement> | null | undefined): HTMLElement | null => ref?.deref() ?? null;

function createFocusReturn(
  originRef: WeakRef<HTMLElement> | null,
  afterRef: WeakRef<HTMLElement> | null,
  beforeRef: WeakRef<HTMLElement> | null,
  listRef: WeakRef<HTMLElement> | null,
): FocusReturn {
  const restore = () => {
    cancelPendingOutside();
    if (tryFocus(deref(originRef))) return;
    if (tryFocus(deref(afterRef))) return;
    if (tryFocus(deref(beforeRef))) return;
    if (focusContainer(deref(listRef))) return;
    focusContainer(document.querySelector<HTMLElement>(MAIN));
  };

  const afterTrigger = () => {
    cancelPendingOutside();
    const origin = deref(originRef);
    if (!usable(origin)) return restore();
    const nodes = document.querySelectorAll<HTMLElement>(FOCUSABLE);
    for (let i = 0; i < nodes.length; i += 1) {
      const element = nodes[i];
      if (
        element &&
        element.tabIndex >= 0 &&
        (origin.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0 &&
        !origin.contains(element) &&
        usable(element)
      ) {
        element.focus();
        return;
      }
    }
    restore();
  };

  const beforeTrigger = () => {
    cancelPendingOutside();
    const origin = deref(originRef);
    if (!usable(origin)) return restore();
    const nodes = document.querySelectorAll<HTMLElement>(FOCUSABLE);
    for (let i = nodes.length - 1; i >= 0; i -= 1) {
      const element = nodes[i];
      if (
        element &&
        element.tabIndex >= 0 &&
        (origin.compareDocumentPosition(element) & (Node.DOCUMENT_POSITION_PRECEDING | Node.DOCUMENT_POSITION_CONTAINS)) !== 0 &&
        !origin.contains(element) &&
        usable(element)
      ) {
        element.focus();
        return;
      }
    }
    restore();
  };

  const toTrigger = () => tryFocus(deref(originRef));

  const afterOutsideClick = (target: EventTarget | null) => {
    cancelPendingOutside();
    const element = target instanceof Element ? target : null;
    // The browser focuses a focusable target after mousedown; leave it to.
    if (element?.closest(FOCUSABLE)) return () => {};
    // The browser drops focus after the mousedown handlers; look once it has.
    const timer = setTimeout(() => {
      if (pendingOutsideTimer === timer) pendingOutsideTimer = undefined;
      const active = document.activeElement;
      if (!active || active === document.body || active.closest("[data-menu-root], [data-closing]")) restore();
    }, 0);
    pendingOutsideTimer = timer;
    return () => {
      clearTimeout(timer);
      if (pendingOutsideTimer === timer) pendingOutsideTimer = undefined;
    };
  };

  return { restore, afterTrigger, beforeTrigger, toTrigger, afterOutsideClick };
}

/** Remembers the element focus returns to. Call it as the menu opens, before it takes focus. */
export function captureFocusReturn(trigger?: HTMLElement | null, fallbackActive?: HTMLElement | null): FocusReturn {
  cancelPendingOutside();
  const origin = (() => {
    if (trigger) return trigger;
    // The pointer or key that opened the menu is the best witness of where it was opened from.
    const event = typeof window !== "undefined" ? window.event : undefined;
    const target = event && ["contextmenu", "click"].includes(event.type) ? event.target : null;
    const fromEvent = target instanceof Element ? target.closest<HTMLElement>(FOCUSABLE) : null;
    if (fromEvent && !fromEvent.closest("[data-menu-root]")) return fromEvent;
    const active = fallbackActive !== undefined ? fallbackActive : document.activeElement;
    return active instanceof HTMLElement && active !== document.body && !active.closest("[data-menu-root]") ? active : null;
  })();
  // The neighbours and the list are noted now: once the element is gone they can't be found.
  const row = origin?.closest<HTMLElement>(ROW) ?? origin;
  return createFocusReturn(
    weak(origin),
    weak(row?.nextElementSibling),
    weak(row?.previousElementSibling),
    weak(row?.parentElement?.closest<HTMLElement>(LIST)),
  );
}

/** Moves focus for one cause of closing; a key pressed outside or a route change leaves it alone. */
export function moveFocus(focusReturn: FocusReturn, cause: CloseCause, target?: EventTarget | null): (() => void) | undefined {
  if (cause === "escape" || cause === "select") focusReturn.restore();
  else if (cause === "tab") focusReturn.afterTrigger();
  else if (cause === "shiftTab") focusReturn.beforeTrigger();
  else if (cause === "outside") return focusReturn.afterOutsideClick(target ?? null);
  return undefined;
}

export interface OverlayWatch {
  inside(target: EventTarget | null): boolean;
  onOutside(cause: CloseCause, target: EventTarget | null): void;
  onKeyDown?(event: KeyboardEvent): void;
}

interface OverlayEntry extends OverlayWatch {
  active: boolean;
}

const overlays: OverlayEntry[] = [];

const isNowhereTarget = (target: EventTarget | null) =>
  target === document.body || target === document.documentElement || target === document;

const trackImmediateStop = (event: Event, run: (isStopped: () => boolean) => void) => {
  let stopped = false;
  const orig = event.stopImmediatePropagation;
  event.stopImmediatePropagation = function stopImmediatePropagationPatched() {
    stopped = true;
    orig.call(event);
  };
  try {
    run(() => stopped);
  } finally {
    event.stopImmediatePropagation = orig;
  }
};

const handleOverlayPointerDown = (event: Event) => {
  const snapshot = [...overlays];
  trackImmediateStop(event, (isStopped) => {
    for (const entry of snapshot) {
      if (isStopped()) break;
      if (entry.active && !entry.inside(event.target)) {
        entry.onOutside("outside", event.target);
      }
    }
  });
};

const handleOverlayKeyDown = (event: KeyboardEvent) => {
  const snapshot = [...overlays];
  const nowhere = isNowhereTarget(event.target);
  const wasInside = new Map<OverlayEntry, boolean>();
  for (const entry of snapshot) {
    if (entry.active) wasInside.set(entry, entry.inside(event.target));
  }
  const handled = new Set<OverlayEntry>();
  let overlayPreventedDefault = false;

  trackImmediateStop(event, (isStopped) => {
    for (let i = snapshot.length - 1; i >= 0; i -= 1) {
      if (isStopped()) return;
      const entry = snapshot[i];
      if (!entry?.active || !entry.onKeyDown) continue;
      const prevDefault = event.defaultPrevented;
      entry.onKeyDown(event);
      if ((!prevDefault && event.defaultPrevented) || !entry.active) {
        handled.add(entry);
        if (!prevDefault && event.defaultPrevented) overlayPreventedDefault = true;
      }
    }
    if (isStopped() || (nowhere && overlayPreventedDefault)) return;
    for (const entry of snapshot) {
      if (isStopped()) break;
      if (!entry.active || handled.has(entry)) continue;
      if (!wasInside.get(entry)) {
        entry.onOutside("away", event.target);
      }
    }
  });
};

const handleOverlayHashChange = () => {
  const snapshot = [...overlays];
  for (const entry of snapshot) {
    if (entry.active) entry.onOutside("away", null);
  }
};

const attachOverlayListeners = () => {
  document.addEventListener("pointerdown", handleOverlayPointerDown, true);
  document.addEventListener("keydown", handleOverlayKeyDown, true);
  window.addEventListener("hashchange", handleOverlayHashChange);
};

const detachOverlayListeners = () => {
  document.removeEventListener("pointerdown", handleOverlayPointerDown, true);
  document.removeEventListener("keydown", handleOverlayKeyDown, true);
  window.removeEventListener("hashchange", handleOverlayHashChange);
};

/**
 * Registers an open overlay (menu or popover) on the shared capture-phase document/window listeners.
 * At most one listener per event type is registered globally, and all are removed when the last
 * overlay closes.
 */
// Known gap, accepted for now: a pointerdown inside the browser panel's webview or an iframe never
// reaches the app, so an open menu stays open. The fix is a host-side signal that reports a webview
// pointerdown as an outside click. Do not approximate it with a window blur: a focus() call from a
// script inside the frame looks the same.
export function watchOverlay(watch: OverlayWatch): () => void {
  const entry: OverlayEntry = { ...watch, active: true };
  overlays.push(entry);
  if (overlays.length === 1) attachOverlayListeners();
  return () => {
    if (!entry.active) return;
    entry.active = false;
    const index = overlays.indexOf(entry);
    if (index >= 0) overlays.splice(index, 1);
    if (overlays.length === 0) detachOverlayListeners();
  };
}

/**
 * Closes on a real user action outside: a pointer press or a key pressed with focus outside, and a
 * route change. A window blur and a programmatic focus change are not user actions and are not
 * heard. Listens in the capture phase so a handler that stops the event can't hide it. Returns the
 * cleanup.
 */
export function watchOutside(inside: (target: EventTarget | null) => boolean, onOutside: (cause: CloseCause, target: EventTarget | null) => void) {
  return watchOverlay({ inside, onOutside });
}
