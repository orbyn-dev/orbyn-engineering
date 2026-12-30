import { useEffect, useRef, type RefObject } from "react";
import { tabbables } from "../../ui/focusReturn";

const OVERLAY_BLOCKER_SELECTOR =
  "dialog[open], [aria-modal='true']:not(.sidebar-drawer), [data-menu-root]:not([data-closing]):not([inert]), [data-popover-root]:not([data-closing]):not([inert])";

const DRAWER_CONTROL_SELECTOR =
  "a[href], button, [role='button'], [role='menuitem'], input, select, textarea, [contenteditable='true']";

function hasOverlayBlocker(): boolean {
  return document.querySelector(OVERLAY_BLOCKER_SELECTOR) !== null;
}

/**
 * Keeps keyboard focus inside the narrow/phone navigation drawer and its toggle button while open,
 * moving initial focus into the drawer on open and closing when a destination link is activated.
 */
export function useDrawerFocusTrap(
  active: boolean,
  containerRef: RefObject<HTMLElement | null>,
  onDismiss: () => void,
) {
  useEffect(() => {
    if (active && containerRef.current) tabbables(containerRef.current)[0]?.focus();
  }, [active, containerRef]);

  useEffect(() => {
    if (!active) return undefined;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (event.defaultPrevented || event.isComposing || hasOverlayBlocker()) return;
        event.preventDefault();
        onDismiss();
        return;
      }
      if (event.key !== "Tab" || !containerRef.current) return;
      if (event.defaultPrevented || hasOverlayBlocker()) return;
      const toggle = document.querySelector<HTMLElement>("[data-sidebar-toggle]");
      const items = [...(toggle ? [toggle] : []), ...tabbables(containerRef.current)];
      if (items.length === 0) {
        event.preventDefault();
        return;
      }
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const focused = document.activeElement as HTMLElement | null;
      const index = focused ? items.indexOf(focused) : -1;
      if (event.shiftKey) {
        if (index <= 0) {
          event.preventDefault();
          last.focus();
        } else if (focused === items[1]) {
          // Jump straight back over inert TitleBar controls between toggle and drawer.
          event.preventDefault();
          first.focus();
        }
      } else if (index === -1 || index === items.length - 1) {
        event.preventDefault();
        first.focus();
      } else if (focused === first && items.length > 1) {
        // Jump straight over inert TitleBar controls between toggle and drawer.
        event.preventDefault();
        items[1]!.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [active, containerRef, onDismiss]);

  useEffect(() => {
    const node = containerRef.current;
    if (!active || !node) return undefined;
    const onClick = (event: MouseEvent) => {
      if (event.defaultPrevented || event.button !== 0) return;
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const target =
        event.target instanceof Element ? event.target : (event.target as Node | null)?.parentElement;
      if (!target || !node.contains(target)) return;
      const control = target.closest(DRAWER_CONTROL_SELECTOR);
      if (
        control instanceof HTMLAnchorElement &&
        control.hasAttribute("href") &&
        control.getAttribute("role") !== "button"
      ) {
        onDismiss();
      }
    };
    // Listen on document after React's delegated click handlers run so defaultPrevented is observed.
    document.addEventListener("click", onClick);
    return () => document.removeEventListener("click", onClick);
  }, [active, containerRef, onDismiss]);
}

/**
 * Escape closes Settings while the page that owns the key is not on the page yet.
 *
 * `SettingsPage` answers Escape itself, with the exclusions a field, menu or dialog needs, and it is a
 * chunk of its own: while that chunk is arriving, or when it did not arrive at all, nothing of the
 * page is up and a person would be held on Settings with no way back. This answers the key instead,
 * with the page's own exclusions (see the handler in `features/settings/SettingsPage.tsx`), so the
 * sidebar's thread search and an open menu keep the key they answer themselves. Anything on top still
 * gets it first: a dialog owns Escape even when its focused button has just been disabled.
 *
 * Pass nothing when the screen has no dismissal of its own to hand over to.
 */
export function useCloseOnEscape(onClose: (() => void) | undefined) {
  const latest = useRef(onClose);
  latest.current = onClose;
  const active = onClose !== undefined;
  useEffect(() => {
    if (!active) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector('dialog[open], [aria-modal="true"], .shell[data-drawer="open"]')) return;
      const target = event.target;
      if (target instanceof Element) {
        if (target.closest('dialog[open], [role="dialog"], [role="menu"], [role="listbox"], [role="combobox"], [contenteditable="true"]')) return;
        if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return;
        if (target instanceof HTMLInputElement && !["checkbox", "radio", "range", "button"].includes(target.type)) return;
      }
      event.preventDefault();
      latest.current?.();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [active]);
}
