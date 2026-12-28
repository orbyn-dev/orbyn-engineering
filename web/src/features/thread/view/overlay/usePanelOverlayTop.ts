import { useLayoutEffect, type RefObject } from "react";
import { useUi } from "../../../../product/state/ui";
import { viewportBounds } from "../../../../ui/usePopover";

/**
 * Aligns `--panel-overlay-top` on `.thread-layout` with the rendered bottom of the thread header
 * in local pre-zoom CSS pixels (`viewportPx / scale`) so wrapped headers across 600–899 px, long
 * titles, and root CSS `zoom` never sit beneath or get split by the overlay panel or scrim.
 */
export function usePanelOverlayTop(
  layoutRef: RefObject<HTMLDivElement | null>,
  headerKey: string | null,
  active: boolean,
): void {
  const uiSize = useUi((state) => state.typography.uiSize);
  useLayoutEffect(() => {
    const layout = layoutRef.current;
    if (!layout || !active) {
      layout?.style.removeProperty("--panel-overlay-top");
      return;
    }
    const header = layout.querySelector<HTMLElement>(":scope > .thread-main > header.topbar");
    if (!header) {
      layout.style.removeProperty("--panel-overlay-top");
      return;
    }
    const sync = () => {
      const headerRect = header.getBoundingClientRect();
      if (headerRect.height <= 0) {
        layout.style.removeProperty("--panel-overlay-top");
        return;
      }
      const layoutRect = layout.getBoundingClientRect();
      const { scale } = viewportBounds();
      const top = Math.max(0, Math.ceil(((headerRect.bottom - layoutRect.top) / scale) * 100) / 100);
      layout.style.setProperty("--panel-overlay-top", `${top}px`);
    };
    sync();
    const cleanups: (() => void)[] = [];
    if (typeof ResizeObserver !== "undefined") {
      const observer = new ResizeObserver(sync);
      observer.observe(header);
      observer.observe(layout);
      cleanups.push(() => observer.disconnect());
    }
    if (typeof MutationObserver !== "undefined") {
      const rootObserver = new MutationObserver(sync);
      rootObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["style"] });
      cleanups.push(() => rootObserver.disconnect());
    }
    return () => {
      for (const cleanup of cleanups) cleanup();
    };
  }, [layoutRef, headerKey, active, uiSize]);
}
