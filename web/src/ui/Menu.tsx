import { ChevronRight, Check } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { captureFocusReturn, moveFocus, watchOutside, type CloseCause } from "./focusReturn";
import { closingProps } from "./Presence";
import { viewportBounds } from "./usePopover";

export interface MenuItem {
  label: string;
  icon?: ReactNode;
  selected?: boolean;
  disabled?: boolean;
  /** Why an item is off, or what it does, on hover. */
  title?: string;
  destructive?: boolean;
  separatorBefore?: boolean;
  /** A small caption drawn above this item, to name the group that starts here. */
  heading?: string;
  /** Shown right-aligned, such as the key that runs the same command. */
  shortcut?: string;
  /** Muted summary of the active setting shown before a submenu chevron. */
  value?: string;
  /** A checkable item: choosing it toggles at once and the menu stays open. */
  keepOpen?: boolean;
  /** A checkable option that closes the menu once chosen: announced as a checkbox, with a plain check on the right when on. */
  checkbox?: boolean;
  /** With `keepOpen`: one of several exclusive choices, announced as a radio item rather than a checkbox. */
  radio?: boolean;
  /** The check sits before the label, in a slot kept for it, so labels line up. Drawn on the selected item. */
  leadCheck?: boolean;
  /** Replaces the label's text where the row needs more than one phrase; `label` stays its name. */
  content?: ReactNode;
  /** Opens a submenu instead of acting. */
  children?: MenuItem[];
  onSelect?(): void;
}

const MENU_EDGE_MARGIN = 8;
const MENU_DEFAULT_MIN_WIDTH = 160;
const MENU_DEFAULT_MAX_WIDTH = 320;

interface HoverState {
  lastPointer: { x: number; y: number } | null;
  guard: { x: number | null; y: number | null } | null;
}

const menuWidthBounds = (minWidth?: number) => {
  const bounds = viewportBounds();
  const availableWidth = Math.max(0, Math.floor(bounds.width - MENU_EDGE_MARGIN * 2));
  const clampedMinWidth = minWidth !== undefined ? Math.min(minWidth, availableWidth) : undefined;
  const resolvedMinWidth =
    clampedMinWidth ?? (availableWidth < MENU_DEFAULT_MIN_WIDTH ? availableWidth : undefined);
  const maxWidth =
    availableWidth < Math.max(MENU_DEFAULT_MAX_WIDTH, minWidth ?? 0) ? availableWidth : undefined;
  return { scale: bounds.scale, minWidth: resolvedMinWidth, maxWidth };
};

/** Keeps the menu 8px inside the scaled viewport, measured by layout size so the opening scale can't shrink it. */
const placed = (element: HTMLElement, before?: number) => {
  const bounds = viewportBounds();
  // A submenu left of its parent ends beside it, however wide its rows are.
  if (before !== undefined) element.style.left = `${before / bounds.scale - element.offsetWidth}px`;
  const rect = element.getBoundingClientRect();
  const left = rect.left / bounds.scale;
  const top = rect.top / bounds.scale;
  const width = element.offsetWidth;
  const height = element.offsetHeight;
  const maxLeft = Math.max(MENU_EDGE_MARGIN, bounds.width - width - MENU_EDGE_MARGIN);
  const maxTop = Math.max(MENU_EDGE_MARGIN, bounds.height - height - MENU_EDGE_MARGIN);
  if (left < MENU_EDGE_MARGIN || left + width > bounds.width - MENU_EDGE_MARGIN) {
    element.style.left = `${Math.min(Math.max(MENU_EDGE_MARGIN, left), maxLeft)}px`;
  }
  if (top < MENU_EDGE_MARGIN || top + height > bounds.height - MENU_EDGE_MARGIN) {
    element.style.top = `${Math.min(Math.max(MENU_EDGE_MARGIN, top), maxTop)}px`;
  }
};

function MenuList({
  x,
  before,
  y,
  origin,
  label,
  heading,
  footer,
  items,
  submenu,
  closing,
  minWidth,
  hoverState,
  onClose,
  onBack,
}: {
  x: number;
  /** Places the right edge here instead of the left edge at `x`. */
  before?: number;
  y: number;
  origin: string;
  label: string;
  heading?: string;
  footer?: string;
  minWidth?: number;
  hoverState: { current: HoverState };
  items: MenuItem[];
  submenu?: boolean;
  closing?: boolean;
  onClose(cause: CloseCause): void;
  onBack?(): void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState<{ label: string; x: number; before?: number; y: number } | null>(null);
  const activeItem = open ? items.find((entry) => entry.label === open.label && entry.children) : undefined;
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const closingRef = useRef(closing);
  closingRef.current = closing;

  const clearHoverTimer = () => {
    clearTimeout(hoverTimer.current);
    hoverTimer.current = undefined;
  };

  useEffect(() => () => clearHoverTimer(), []);
  useEffect(() => {
    if (closing) clearHoverTimer();
  }, [closing]);

  useLayoutEffect(() => { if (ref.current) placed(ref.current, before); }, [x, y, before]);

  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    (element.querySelector<HTMLElement>(":scope > button:not(:disabled)") ?? element).focus();
  }, []);

  // A menu may grow while open (e.g. a keepOpen radio revealing extra controls) or open
  // before its actions are available. Always re-clamp inside the viewport, and hand focus
  // to the first enabled item only when the menu container itself still holds focus.
  useLayoutEffect(() => {
    const element = ref.current;
    if (closing || !element) return;
    placed(element, before);
    if (document.activeElement === element) {
      element.querySelector<HTMLElement>(":scope > button:not(:disabled)")?.focus();
    }
  }, [items, closing, before]);

  const openSubmenu = (item: MenuItem, button: HTMLElement) => {
    clearHoverTimer();
    hoverState.current.guard = null;
    const rect = button.getBoundingClientRect();
    const { scale, width } = viewportBounds();
    const fits = rect.right / scale + 200 < width;
    setOpen({
      label: item.label,
      x: fits ? rect.right + 4 * scale : rect.left - 204 * scale,
      ...(fits ? {} : { before: rect.left - 4 * scale }),
      y: rect.top - 4 * scale,
    });
  };

  const scheduleHover = (item: MenuItem, button: HTMLElement, fromMove: boolean) => {
    if (closingRef.current) return;
    if (fromMove && hoverTimer.current !== undefined) return;
    if (fromMove) {
      const wantsOpen = Boolean(item.children && !item.disabled);
      if (wantsOpen ? open?.label === item.label : open === null) return;
    }
    clearHoverTimer();
    hoverTimer.current = setTimeout(() => {
      hoverTimer.current = undefined;
      if (closingRef.current) return;
      if (item.children && !item.disabled) openSubmenu(item, button);
      else setOpen(null);
    }, 100);
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (activeItem) return;
    const buttons = [...(ref.current?.querySelectorAll<HTMLElement>(":scope > button:not(:disabled)") ?? [])];
    const at = buttons.indexOf(document.activeElement as HTMLElement);
    if (event.key === "Escape") {
      event.stopPropagation();
      event.preventDefault();
      clearHoverTimer();
      if (onBack) onBack();
      else onClose("escape");
    } else if (event.key === "Tab") {
      event.preventDefault();
      clearHoverTimer();
      onClose(event.shiftKey ? "shiftTab" : "tab");
    } else if (event.key === "ArrowLeft" && submenu) {
      event.preventDefault();
      event.stopPropagation();
      clearHoverTimer();
      onBack?.();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      buttons[(at + step + buttons.length) % buttons.length]?.focus();
    } else if (event.key === "ArrowRight") {
      const button = buttons[at];
      const item = items.find((entry) => entry.label === button?.dataset.label);
      if (button && item?.children) {
        event.preventDefault();
        openSubmenu(item, button);
      }
    }
  };

  const widthBounds = menuWidthBounds(minWidth);
  const { scale } = widthBounds;

  return (
    <>
      <div
        ref={ref}
        className="popup-menu"
        role="menu"
        tabIndex={-1}
        aria-label={label}
        data-menu-root
        style={{
          left: x / scale,
          top: y / scale,
          transformOrigin: origin,
          ...(widthBounds.maxWidth !== undefined ? { maxWidth: widthBounds.maxWidth } : {}),
          ...(widthBounds.minWidth !== undefined ? { minWidth: widthBounds.minWidth } : {}),
        }}
        data-origin={origin}
        onKeyDown={onKeyDown}
        onPointerLeave={() => {
          clearHoverTimer();
        }}
        {...closingProps(closing)}
      >
        {heading ? <div className="menu-heading" role="presentation">{heading}</div> : null}
        {items.map((item, index) => (
          <FragmentRow key={item.label} separator={item.separatorBefore === true && index > 0} heading={item.heading}>
            <button
              type="button"
              role={item.keepOpen ? (item.radio ? "menuitemradio" : "menuitemcheckbox") : item.checkbox ? "menuitemcheckbox" : "menuitem"}
              aria-checked={item.keepOpen || item.checkbox ? item.selected === true : undefined}
              data-label={item.label}
              aria-label={item.content || item.value ? item.label : undefined}
              aria-description={item.value || undefined}
              data-destructive={item.destructive || undefined}
              aria-haspopup={item.children ? "menu" : undefined}
              aria-expanded={item.children ? activeItem?.label === item.label : undefined}
              disabled={item.disabled}
              aria-disabled={item.disabled || undefined}
              title={item.title ?? (item.value ? `${item.label}: ${item.value}` : undefined)}
              aria-current={item.keepOpen || item.checkbox ? undefined : item.selected || undefined}
              data-checked={item.keepOpen && item.selected ? "" : undefined}
              data-option-on={item.checkbox && item.selected ? "" : undefined}
              onPointerEnter={(event) => {
                const hasCoords = Number.isFinite(event.clientX) && Number.isFinite(event.clientY);
                const guard = hoverState.current.guard;
                // Ignore synthesized pointerenter when dismissing a submenu uncovers the item under a stationary pointer.
                if (guard) {
                  if (!hasCoords || guard.x === null) {
                    hoverState.current.guard = hasCoords ? { x: event.clientX, y: event.clientY } : guard;
                    return;
                  }
                  if (event.clientX === guard.x && event.clientY === guard.y) return;
                  hoverState.current.guard = null;
                }
                if (hasCoords) hoverState.current.lastPointer = { x: event.clientX, y: event.clientY };
                scheduleHover(item, event.currentTarget, false);
              }}
              onPointerMove={(event) => {
                const hasCoords = Number.isFinite(event.clientX) && Number.isFinite(event.clientY);
                if (hasCoords) hoverState.current.lastPointer = { x: event.clientX, y: event.clientY };
                const guard = hoverState.current.guard;
                if (guard) {
                  if (!hasCoords || (guard.x !== null && event.clientX === guard.x && event.clientY === guard.y)) return;
                  hoverState.current.guard = null;
                }
                scheduleHover(item, event.currentTarget, true);
              }}
              onClick={(event) => {
                if (item.children) {
                  openSubmenu(item, event.currentTarget);
                  return;
                }
                // Focus is back on the opener before the action runs, so a dialog it opens returns there.
                if (!item.keepOpen) onClose("select");
                item.onSelect?.();
              }}
            >
              {item.leadCheck ? (
                <span className="menu-lead">{item.selected ? <Check size={14} aria-hidden /> : null}</span>
              ) : null}
              {item.icon}
              {item.content ?? <span className="menu-label">{item.label}</span>}
              {item.value ? <span className="menu-value">{item.value}</span> : null}
              {item.shortcut ? <kbd className="menu-shortcut">{item.shortcut}</kbd> : null}
              {(item.keepOpen || item.checkbox) && item.selected && !item.leadCheck ? <Check size={14} className="menu-check" aria-hidden /> : null}
              {item.children ? <ChevronRight size={14} className="menu-chev" aria-hidden /> : null}
            </button>
          </FragmentRow>
        ))}
        {footer ? <div className="menu-heading" role="presentation">{footer}</div> : null}
      </div>
      {open && activeItem?.children ? (
        <MenuList
          x={open.x}
          before={open.before}
          y={open.y}
          origin="top left"
          label={activeItem.label}
          items={activeItem.children}
          submenu
          closing={closing}
          hoverState={hoverState}
          onClose={onClose}
          onBack={() => {
            const label = activeItem.label;
            clearHoverTimer();
            hoverState.current.guard = hoverState.current.lastPointer
              ? { ...hoverState.current.lastPointer }
              : { x: null, y: null };
            setOpen(null);
            ref.current?.querySelector<HTMLElement>(`[data-label="${CSS.escape(label)}"]`)?.focus();
          }}
        />
      ) : null}
    </>
  );
}

function FragmentRow({ separator, heading, children }: { separator: boolean; heading?: string; children: ReactNode }) {
  return (
    <>
      {separator ? <hr className="menu-separator" /> : null}
      {heading ? <div className="menu-heading" role="presentation">{heading}</div> : null}
      {children}
    </>
  );
}

const isModal = (dialog: HTMLDialogElement) => {
  try {
    return dialog.matches(":modal");
  } catch {
    return false;
  }
};

/**
 * A modal dialog sits in the top layer, above anything in the body, so a menu opened from one
 * has to live inside it. The last open modal in document order stands in for the topmost; the
 * app never opens a second modal that sits earlier in the document than the first.
 */
function menuHost(): HTMLElement {
  const modals = [...document.querySelectorAll<HTMLDialogElement>("dialog[open]")].filter(isModal);
  return modals.at(-1) ?? document.body;
}

/**
 * A popup at a point, scaling from its origin, with submenus. Arrow keys, Enter and Escape work.
 * Wrap it in `Presence` to fade out on close; `closing` is set by that wrapper.
 */
export function Menu({
  x,
  y,
  origin = "top left",
  followExit,
  trigger,
  label,
  heading,
  footer,
  items,
  closing,
  minWidth,
  onClose,
}: {
  x: number;
  y: number;
  origin?: "top left" | "bottom left" | "bottom right";
  label: string;
  /** Follow horizontal movement until this already-closing pane leaves the layout. */
  followExit?: Element | null;
  /** Pointer activation can leave focus on an unrelated control. */
  trigger?: HTMLElement;
  /** The least width in px, for a menu the design draws wider than its longest label. */
  minWidth?: number;
  /** A small caption above the items, such as "Hidden tabs". */
  heading?: string;
  /** A small note after the last item, in the heading's style. */
  footer?: string;
  items: MenuItem[];
  closing?: boolean;
  onClose(): void;
}) {
  // Taken as the menu opens, before it takes focus.
  const [focusReturn] = useState(() => captureFocusReturn(trigger));
  const [opener] = useState(() => trigger ?? document.activeElement);
  const [offset, setOffset] = useState(0);
  const moved = useRef(false);
  const dismiss = (cause: CloseCause, target?: EventTarget | null) => {
    if (closing || moved.current) return;
    moved.current = true;
    // Do not cancel `afterOutsideClick` on menu unmount: non-Presence callers unmount
    // synchronously inside `onClose()` while the trigger stays connected and expects focus return.
    moveFocus(focusReturn, cause, target);
    onClose();
  };
  const latest = useRef(dismiss);
  latest.current = dismiss;

  useEffect(() => {
    // A menu that is leaving must not close the one that replaced it.
    if (closing) return;
    // Only a real user action outside closes it: a pointer press or a key pressed elsewhere, or a
    // route change. A window blur or a programmatic focus change does not.
    return watchOutside(
      (target) => !!(target as Element | null)?.closest?.("[data-menu-root]"),
      (cause, target) => latest.current(cause, target),
    );
  }, [closing]);

  // Coordinates come from a single click. If a split pane moves that point,
  // dismiss the whole chain rather than leave a stale submenu above another row.
  useLayoutEffect(() => {
    if (closing) return;
    const viewport = window.visualViewport;
    const dismissMovedMenu = () => latest.current("escape");
    window.addEventListener("resize", dismissMovedMenu);
    viewport?.addEventListener("resize", dismissMovedMenu);
    let initial = opener?.getBoundingClientRect();
    const originLeft = initial?.left;
    let exit = followExit;
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => {
      if (!initial || !opener) return;
      const rect = opener.getBoundingClientRect();
      if (exit?.isConnected && !exit.hasAttribute("data-closing")) exit = null;
      if (exit && originLeft !== undefined) {
        if (!exit.isConnected) exit = null;
        if (opener.isConnected && rect.top === initial.top && rect.width === initial.width && rect.height === initial.height) {
          setOffset(rect.left - originLeft);
          initial = rect;
          return;
        }
      }
      if (!opener.isConnected || rect.left !== initial.left || rect.top !== initial.top ||
          rect.width !== initial.width || rect.height !== initial.height) dismissMovedMenu();
    });
    // Removal reports a zero-size pane even when its last frame left the anchor still.
    if (exit) observer?.observe(exit);
    for (let node = opener; node && node !== document.body; node = node.parentElement) observer?.observe(node);
    return () => {
      window.removeEventListener("resize", dismissMovedMenu);
      viewport?.removeEventListener("resize", dismissMovedMenu);
      observer?.disconnect();
    };
  }, [closing, opener, followExit]);

  // Closed from outside (the trigger toggling it): the same as Escape, unless focus moved on already.
  useLayoutEffect(() => {
    if (!closing || moved.current) return;
    moved.current = true;
    const active = document.activeElement;
    if (!active || active === document.body || active.closest("[data-menu-root]")) focusReturn.restore();
  }, [closing, focusReturn]);

  // One shared pointer/guard state and one capture listener pair protects all submenu levels together.
  const hoverState = useRef<HoverState>({ lastPointer: null, guard: null });
  useEffect(() => {
    if (closing) return;
    const onDocPointerMove = (event: PointerEvent) => {
      if (!Number.isFinite(event.clientX) || !Number.isFinite(event.clientY)) return;
      hoverState.current.lastPointer = { x: event.clientX, y: event.clientY };
      const guard = hoverState.current.guard;
      if (guard && (guard.x === null || event.clientX !== guard.x || event.clientY !== guard.y)) {
        hoverState.current.guard = null;
      }
    };
    const onDocPointerDown = (event: PointerEvent) => {
      if (!Number.isFinite(event.clientX) || !Number.isFinite(event.clientY)) return;
      hoverState.current.lastPointer = { x: event.clientX, y: event.clientY };
    };
    document.addEventListener("pointermove", onDocPointerMove, { capture: true, passive: true });
    document.addEventListener("pointerdown", onDocPointerDown, { capture: true, passive: true });
    return () => {
      document.removeEventListener("pointermove", onDocPointerMove, { capture: true });
      document.removeEventListener("pointerdown", onDocPointerDown, { capture: true });
    };
  }, [closing]);

  // Chosen once, so a dialog opening or closing behind the menu doesn't remount it.
  const [host] = useState(menuHost);
  return createPortal(
    <MenuList
      x={x + offset}
      y={y}
      origin={origin}
      label={label}
      heading={heading}
      footer={footer}
      items={items}
      closing={closing}
      minWidth={minWidth}
      hoverState={hoverState}
      onClose={dismiss}
    />,
    host,
  );
}
