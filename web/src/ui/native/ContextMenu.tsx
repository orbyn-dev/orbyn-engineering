import {
  Fragment,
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
import { usePopover } from "../usePopover";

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
const ENABLED_MENU_ITEM_SELECTOR =
  '[role="menuitem"]:not(:disabled), [role="menuitemradio"]:not(:disabled), [role="menuitemcheckbox"]:not(:disabled)';

/** Arrow/Home/End focus navigation across enabled menu item buttons inside a menu container. */
export function handleMenuItemKeyDown(
  event: KeyboardEvent<HTMLElement>,
  container: HTMLElement | null,
): void {
  const items = [
    ...(container?.querySelectorAll<HTMLButtonElement>(ENABLED_MENU_ITEM_SELECTOR) ?? []),
  ];
  if (items.length === 0) return;
  const currentIdx = items.indexOf(document.activeElement as HTMLButtonElement);

  if (event.key === "ArrowDown") {
    event.preventDefault();
    items[(currentIdx + 1 + items.length) % items.length]?.focus();
  } else if (event.key === "ArrowUp") {
    event.preventDefault();
    items[(currentIdx - 1 + items.length) % items.length]?.focus();
  } else if (event.key === "Home") {
    event.preventDefault();
    items[0]?.focus();
  } else if (event.key === "End") {
    event.preventDefault();
    items[items.length - 1]?.focus();
  }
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
  const [host, setHost] = useState<HTMLElement | null>(null);
  const [coords, setCoords] = useState<{ top: number; left: number }>({ top: 0, left: 0 });

  const { dismiss } = usePopover({
    kind: "menu",
    root: menuRef,
    trigger: () => anchorRef?.current ?? undefined,
    active: open,
    onClose,
  });

  const posX = position?.x;
  const posY = position?.y;

  useLayoutEffect(() => {
    if (!open) return;
    // A modal makes the rest of the document inert. Measure and focus the
    // menu only after it has mounted in the trigger's own dialog.
    const owner = anchorRef?.current?.closest<HTMLDialogElement>("dialog[open]") ?? document.body;
    if (host !== owner) {
      setHost(owner);
      return;
    }
    const menu = menuRef.current;
    if (!menu) return;

    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const menuW = menu.offsetWidth || 200;
    const menuH = menu.offsetHeight || 120;

    let rawLeft = EDGE_MARGIN;
    let rawTop = EDGE_MARGIN;

    if (posX !== undefined && posY !== undefined) {
      rawLeft = posX;
      rawTop = posY;
    } else if (anchorRef?.current) {
      const rect = anchorRef.current.getBoundingClientRect();
      rawLeft = rect.left;
      const belowTop = rect.bottom + ANCHOR_GAP;
      const fitsBelow = belowTop + menuH <= vh - EDGE_MARGIN;
      rawTop = fitsBelow ? belowTop : Math.max(EDGE_MARGIN, rect.top - ANCHOR_GAP - menuH);
    }

    const maxLeft = Math.max(EDGE_MARGIN, vw - menuW - EDGE_MARGIN);
    const maxTop = Math.max(EDGE_MARGIN, vh - menuH - EDGE_MARGIN);

    setCoords({
      left: Math.min(Math.max(EDGE_MARGIN, rawLeft), maxLeft),
      top: Math.min(Math.max(EDGE_MARGIN, rawTop), maxTop),
    });

    menu.querySelector<HTMLButtonElement>(ENABLED_MENU_ITEM_SELECTOR)?.focus();
  }, [open, posX, posY, anchorRef, host]);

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
      aria-label={ariaLabel}
      className={menuClasses}
      style={{ top: coords.top, left: coords.left }}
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
