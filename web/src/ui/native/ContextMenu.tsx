import {
  Fragment,
  useCallback,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { usePopover, viewportBounds } from "../usePopover";

export interface ContextMenuItem {
  id: string;
  label: string;
  icon?: ReactNode;
  shortcut?: string;
  description?: string;
  checked?: boolean;
  destructive?: boolean;
  disabled?: boolean;
  onSelect(): void;
}

export interface ContextMenuSection {
  id?: string;
  label?: string;
  items: readonly ContextMenuItem[];
}

export interface ContextMenuPosition {
  x: number;
  y: number;
}

export interface ContextMenuProps {
  sections: readonly ContextMenuSection[];
  open: boolean;
  onClose(): void;
  anchorRef?: RefObject<HTMLElement | null>;
  position?: ContextMenuPosition | null;
  ariaLabel: string;
  className?: string;
}

const EDGE_MARGIN = 8;
const ANCHOR_GAP = 6;
const MIN_ANCHORED_HEIGHT = 120;
const ENABLED_MENU_ITEM_SELECTOR =
  '[role="menuitem"]:not(:disabled), [role="menuitemradio"]:not(:disabled), [role="menuitemcheckbox"]:not(:disabled)';

/** Arrow/Home/End focus navigation across enabled menu item buttons inside a menu container. */
export function handleMenuItemKeyDown(
  event: KeyboardEvent<HTMLElement>,
  container: HTMLElement | null,
): void {
  if (
    event.key !== "ArrowDown" &&
    event.key !== "ArrowUp" &&
    event.key !== "Home" &&
    event.key !== "End"
  ) {
    return;
  }
  event.preventDefault();
  event.stopPropagation();

  const items = [
    ...(container?.querySelectorAll<HTMLButtonElement>(ENABLED_MENU_ITEM_SELECTOR) ?? []),
  ];
  if (items.length === 0) return;
  const currentIdx = items.indexOf(document.activeElement as HTMLButtonElement);

  if (event.key === "ArrowDown") {
    items[(currentIdx + 1 + items.length) % items.length]?.focus();
  } else if (event.key === "ArrowUp") {
    const nextIdx = currentIdx === -1 ? items.length - 1 : (currentIdx - 1 + items.length) % items.length;
    items[nextIdx]?.focus();
  } else if (event.key === "Home") {
    items[0]?.focus();
  } else if (event.key === "End") {
    items[items.length - 1]?.focus();
  }
}

interface MenuCoords {
  top: number;
  left: number;
  maxWidth?: number;
  maxHeight?: number;
}

export function ContextMenu({
  sections,
  open,
  onClose,
  anchorRef,
  position,
  ariaLabel,
  className,
}: ContextMenuProps): JSX.Element | null {
  const idPrefix = useId();
  const menuRef = useRef<HTMLDivElement>(null);
  const focusedOnOpen = useRef(false);
  const [host, setHost] = useState<HTMLElement | null>(null);
  const [coords, setCoords] = useState<MenuCoords>({ top: 0, left: 0 });

  const { dismiss } = usePopover({
    kind: "menu",
    root: menuRef,
    trigger: () => anchorRef?.current ?? undefined,
    active: open,
    resize: "keep",
    onClose,
  });

  const posX = position?.x;
  const posY = position?.y;
  const sectionsKey = sections
    .map(
      (section) =>
        `${section.id ?? ""}\0${section.label ?? ""}\0` +
        section.items
          .map(
            (item) =>
              `${item.id}\0${item.label}\0${item.description ?? ""}\0${item.shortcut ?? ""}\0${item.disabled ? "1" : "0"}`,
          )
          .join("\u0002"),
    )
    .join("\u0001");

  useLayoutEffect(() => {
    if (!open) {
      setHost(null);
      setCoords({ top: 0, left: 0 });
      focusedOnOpen.current = false;
      return;
    }
    // A modal makes the rest of the document inert. Measure and focus the
    // menu only after it has mounted in the trigger's own dialog.
    const owner = anchorRef?.current?.closest<HTMLDialogElement>("dialog[open]") ?? document.body;
    if (host !== owner) setHost(owner);
  }, [open, anchorRef, host]);

  const place = useCallback(() => {
    const menu = menuRef.current;
    if (!menu) return;

    if (host instanceof HTMLDialogElement) {
      for (const motion of host.getAnimations?.() ?? []) {
        if (motion.playState === "running" && "transitionProperty" in motion &&
          (motion.transitionProperty === "scale" || motion.transitionProperty === "translate")) {
          motion.finish();
        }
      }
    }

    const { scale, width: vw, height: vh } = viewportBounds();
    const availableWidth = Math.max(0, Math.floor(vw - EDGE_MARGIN * 2));
    const availableHeight = Math.max(0, Math.floor(vh - EDGE_MARGIN * 2));

    const prevScrollTop = menu.scrollTop;
    menu.style.left = "0px";
    menu.style.maxWidth = `${availableWidth}px`;
    menu.style.maxHeight = "";

    const measuredW = menu.offsetWidth || Math.min(200, availableWidth);
    const measuredH = Math.max(menu.offsetHeight, menu.scrollHeight) || Math.min(120, availableHeight);
    const menuW = Math.min(measuredW, availableWidth);

    let rawLeft = EDGE_MARGIN;
    let rawTop = EDGE_MARGIN;
    let maxHeight = availableHeight;

    if (posX !== undefined && posY !== undefined) {
      rawLeft = posX / scale;
      rawTop = posY / scale;
    } else if (anchorRef?.current) {
      const rect = anchorRef.current.getBoundingClientRect();
      const rectLeft = rect.left / scale;
      const rectTop = rect.top / scale;
      const rectBottom = rect.bottom / scale;
      rawLeft = rectLeft;
      const spaceBelow = Math.max(0, Math.floor(vh - EDGE_MARGIN - (rectBottom + ANCHOR_GAP)));
      const spaceAbove = Math.max(0, Math.floor(rectTop - ANCHOR_GAP - EDGE_MARGIN));
      const placeAbove = measuredH > spaceBelow && spaceAbove > spaceBelow;
      const sideSpace = placeAbove ? spaceAbove : spaceBelow;
      if (sideSpace >= MIN_ANCHORED_HEIGHT || measuredH <= sideSpace) {
        maxHeight = Math.min(availableHeight, sideSpace);
      }
      const renderedH = Math.min(measuredH, maxHeight);
      rawTop = placeAbove ? rectTop - ANCHOR_GAP - renderedH : rectBottom + ANCHOR_GAP;
    }

    const renderedH = Math.min(measuredH, maxHeight);
    const maxLeft = Math.max(EDGE_MARGIN, vw - menuW - EDGE_MARGIN);
    const maxTop = Math.max(EDGE_MARGIN, vh - renderedH - EDGE_MARGIN);
    const left = Math.min(Math.max(EDGE_MARGIN, rawLeft), maxLeft);
    const top = Math.min(Math.max(EDGE_MARGIN, rawTop), maxTop);

    menu.style.left = `${left}px`;
    menu.style.top = `${top}px`;
    menu.style.maxHeight = `${maxHeight}px`;
    menu.scrollTop = prevScrollTop;

    setCoords((prev) =>
      prev.left === left && prev.top === top &&
      prev.maxWidth === availableWidth && prev.maxHeight === maxHeight
        ? prev
        : { left, top, maxWidth: availableWidth, maxHeight },
    );
  }, [posX, posY, anchorRef, host]);

  useLayoutEffect(() => {
    if (!open || !host) return;
    place();

    const anchored = posX === undefined || posY === undefined;
    const onResize = () => { place(); };
    const onScroll = (event: Event) => {
      const target = event.target;
      if (target instanceof Node && menuRef.current?.contains(target)) return;
      const anchor = anchorRef?.current;
      if (target !== document && target !== document.documentElement &&
        !(anchor && target instanceof Node && target.contains(anchor))) {
        return;
      }
      place();
    };
    const viewport = window.visualViewport;
    window.addEventListener("resize", onResize);
    viewport?.addEventListener("resize", onResize);
    if (anchored) window.addEventListener("scroll", onScroll, true);

    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => { place(); });
    if (menuRef.current) observer?.observe(menuRef.current);
    if (anchored && anchorRef?.current) observer?.observe(anchorRef.current);

    return () => {
      window.removeEventListener("resize", onResize);
      viewport?.removeEventListener("resize", onResize);
      if (anchored) window.removeEventListener("scroll", onScroll, true);
      observer?.disconnect();
    };
  }, [open, host, place, sectionsKey, anchorRef, posX, posY]);

  useLayoutEffect(() => {
    if (!open || !host) return;
    const menu = menuRef.current;
    if (!menu) return;
    const first = menu.querySelector<HTMLButtonElement>(ENABLED_MENU_ITEM_SELECTOR);
    if (!focusedOnOpen.current) {
      focusedOnOpen.current = true;
      (first ?? menu).focus();
      return;
    }
    if (document.activeElement === menu && first) {
      first.focus();
    }
  }, [open, host, sectionsKey]);

  if (!open || !host) return null;

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    handleMenuItemKeyDown(event, menuRef.current);
  };

  const visibleSections = sections.filter((section) => section.items.length > 0);
  const menuClasses = className
    ? `native-popover-surface native-context-menu ${className}`
    : "native-popover-surface native-context-menu";

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      tabIndex={-1}
      aria-label={ariaLabel}
      className={menuClasses}
      style={{
        top: coords.top,
        left: coords.left,
        ...(coords.maxWidth !== undefined ? { maxWidth: coords.maxWidth } : {}),
        ...(coords.maxHeight !== undefined ? { maxHeight: coords.maxHeight } : {}),
      }}
      onKeyDown={handleKeyDown}
    >
      {visibleSections.map((section, sectionIndex) => (
        <Fragment key={section.id ?? section.label ?? sectionIndex}>
          {sectionIndex > 0 ? <div role="separator" className="native-context-divider" /> : null}
          {section.label ? <div className="native-context-heading">{section.label}</div> : null}
          {section.items.map((raw, itemIndex) => {
            const description = raw.description?.trim() || undefined;
            const item = description ? { ...raw, shortcut: description } : raw;
            const isRadio = item.checked !== undefined;
            const descId = description ? `${idPrefix}-desc-${sectionIndex}-${itemIndex}` : undefined;
            return (
              <button
                key={item.id}
                type="button"
                role={isRadio ? "menuitemradio" : "menuitem"}
                aria-checked={isRadio ? item.checked : undefined}
                aria-describedby={descId}
                disabled={item.disabled}
                className="native-context-item"
                data-destructive={item.destructive ? "true" : undefined}
                onClick={() => {
                  if (item.disabled) return;
                  dismiss("select");
                  item.onSelect();
                }}
              >
                {item.icon !== undefined && item.icon !== null ? (
                  <span className="native-context-icon" aria-hidden="true">
                    {item.icon}
                  </span>
                ) : null}
                <span className="native-context-label">{item.label}</span>
                {item.shortcut ? (
                  <kbd id={descId} className="native-context-shortcut" aria-hidden="true">
                    {item.shortcut}
                  </kbd>
                ) : null}
              </button>
            );
          })}
        </Fragment>
      ))}
    </div>,
    host,
  );
}
