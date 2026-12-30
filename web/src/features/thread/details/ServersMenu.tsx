import { useLayoutEffect, useState } from "react";
import type { LocalServer } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { copyText } from "../../../product/ui/copyText";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { viewportBounds, type ViewportBounds } from "../../../ui/usePopover";
import { stopThreadServer } from "../api";

const MENU_EDGE_MARGIN = 8;
const MENU_MIN_WIDTH = 160;
const MENU_PADDING = 5;
const SUBMENU_PLACEMENT_WIDTH = 200;
const SUBMENU_GAP = 4;
const ADJACENT_MIN_VIEWPORT_WIDTH = MENU_EDGE_MARGIN * 2 + MENU_MIN_WIDTH * 2 + SUBMENU_GAP;

interface LocalRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

/** Formats a local server's host and port for display and action labels. */
export const serverAddress = (server: LocalServer): string => `localhost:${server.port}`;

/**
 * True when two minimum-width menus cannot fit side by side inside the scaled viewport
 * margins without overlapping (`Menu.tsx` clamps within 8px of both viewport edges).
 */
export function needsCompactSubmenuHeading(bounds: ViewportBounds = viewportBounds()): boolean {
  return bounds.width < ADJACENT_MIN_VIEWPORT_WIDTH;
}

/** Uses layout dimensions (`offsetWidth`/`offsetHeight`) so `@starting-style` scale does not under-measure. */
function localMenuRect(element: HTMLElement, scale: number): LocalRect {
  const rect = element.getBoundingClientRect();
  const left = rect.left / scale;
  const top = rect.top / scale;
  const width = element.offsetWidth > 0 ? element.offsetWidth : rect.width / scale;
  const height = element.offsetHeight > 0 ? element.offsetHeight : rect.height / scale;
  return { left, top, right: left + width, bottom: top + height, width, height };
}

function rectsOverlap(a: LocalRect, b: LocalRect): boolean {
  return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

/**
 * Popup menu for >3 local servers. When adjacent parent and submenu surfaces cannot fit
 * side by side without overlapping, includes a compact heading with the target server
 * address at the top of each submenu so Stop/Open/Copy never lose their target.
 */
export function ServersMenu({
  x,
  y,
  threadId,
  servers,
  closing,
  onOpen,
  onReload,
  onError,
  onClose,
}: {
  x: number;
  y: number;
  threadId: string;
  servers: readonly LocalServer[];
  closing?: boolean;
  onOpen(server: LocalServer): void;
  onReload(): Promise<void>;
  onError(message: string): void;
  onClose(): void;
}) {
  const [compact, setCompact] = useState(() => needsCompactSubmenuHeading());

  useLayoutEffect(() => {
    if (closing || compact) return;
    const addresses = new Set(servers.map(serverAddress));
    const measure = () => {
      const bounds = viewportBounds();
      if (needsCompactSubmenuHeading(bounds)) {
        setCompact(true);
        return;
      }
      const openMenus = [...document.querySelectorAll<HTMLElement>('[data-menu-root][role="menu"]')].filter(
        (element) => !element.hasAttribute("data-closing"),
      );
      const parent = openMenus.find((element) => element.getAttribute("aria-label") === "Local servers");
      if (!parent) return;
      const { scale, width } = bounds;
      const parentRect = localMenuRect(parent, scale);
      if (parentRect.width <= 0) return;

      const child = openMenus.find(
        (element) => element !== parent && addresses.has(element.getAttribute("aria-label") ?? ""),
      );
      const childRect = child ? localMenuRect(child, scale) : null;
      const childWidth = childRect && childRect.width > 0 ? childRect.width : MENU_MIN_WIDTH;

      const fitsRight =
        parentRect.right - MENU_PADDING + SUBMENU_PLACEMENT_WIDTH < width &&
        parentRect.right - MENU_PADDING + SUBMENU_GAP + childWidth <= width - MENU_EDGE_MARGIN;
      const fitsLeft = parentRect.left - SUBMENU_GAP - childWidth >= MENU_EDGE_MARGIN;
      if (!fitsRight && !fitsLeft) {
        setCompact(true);
        return;
      }

      if (!childRect || childRect.width <= 0) return;
      // Right-opening submenus sit at parentRight - 1 (4px past the 5px-padded menuitem), so
      // check overlap against the parent's content column rather than its outer padded box.
      const parentContentRect: LocalRect = {
        ...parentRect,
        left: parentRect.left + MENU_PADDING,
        right: parentRect.right - MENU_PADDING,
        width: Math.max(0, parentRect.width - MENU_PADDING * 2),
      };
      if (rectsOverlap(childRect, parentContentRect)) {
        setCompact(true);
      }
    };

    measure();
    const parent = document.querySelector<HTMLElement>(
      '[data-menu-root][role="menu"][aria-label="Local servers"]:not([data-closing])',
    );
    const host = parent?.parentElement;
    if (!host || typeof MutationObserver === "undefined") return;
    const observer = new MutationObserver(measure);
    observer.observe(host, { childList: true });
    return () => observer.disconnect();
  }, [closing, compact, servers]);

  const items: MenuItem[] = servers.map((server) => {
    const target = serverAddress(server);
    return {
      label: target,
      children: [
        {
          label: "Open",
          ...(compact ? { heading: target } : {}),
          onSelect: () => onOpen(server),
        },
        {
          label: "Copy",
          onSelect: () => void copyText(target, "Copied address"),
        },
        ...(server.in_checkout
          ? [
              {
                label: "Stop",
                destructive: true,
                onSelect: () => {
                  stopThreadServer(threadId, server.pid).then(
                    () => onReload(),
                    (failure: unknown) => onError(`Couldn\u2019t stop it. ${toFailure(failure).message}`),
                  );
                },
              },
            ]
          : []),
      ],
    };
  });

  return <Menu x={x} y={y} label="Local servers" items={items} closing={closing} onClose={onClose} />;
}
