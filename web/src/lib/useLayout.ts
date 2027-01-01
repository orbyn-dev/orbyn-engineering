import { useCallback, useSyncExternalStore } from "react";

/**
 * The window's layout, by width (Engineer Designs, "Window widths and layouts"):
 * - phone, under 600: one column; the sidebar has the page to itself on the home screen and is a
 *   full-screen sheet over any other page, and the side panel is a full-screen sheet too;
 * - small, 600 to 899: the sidebar is a drawer, the side panel an overlay;
 * - medium, 900 to 1023: the sidebar stays docked, the side panel is an overlay;
 * - wide, 1024 and up: sidebar, thread and side panel all docked;
 * - xwide, 1600 and up: the details card fits beside the panel as well.
 */
export type LayoutWidth = "phone" | "small" | "medium" | "wide" | "xwide";

/** The first width of each layout above phone. */
export const SMALL_FROM = 600;
export const MEDIUM_FROM = 900;
export const WIDE_FROM = 1024;
export const XWIDE_FROM = 1600;

const PHONE = `(max-width: ${SMALL_FROM - 1}px)`;
const SMALL = `(max-width: ${MEDIUM_FROM - 1}px)`;
const WIDE = `(min-width: ${WIDE_FROM}px)`;
const XWIDE = `(min-width: ${XWIDE_FROM}px)`;

/** The layout a window of this width gets. */
export function layoutForWidth(width: number): LayoutWidth {
  if (width < SMALL_FROM) return "phone";
  if (width < MEDIUM_FROM) return "small";
  if (width < WIDE_FROM) return "medium";
  return width >= XWIDE_FROM ? "xwide" : "wide";
}

type MatchMediaFn = typeof window.matchMedia;

function createMediaBus<T>(queries: readonly string[], compute: () => T) {
  let cachedFn: MatchMediaFn | null = null;
  let activeQueries: MediaQueryList[] = [];
  let cachedSnapshot: T | undefined;
  let hasSnapshot = false;
  const listeners = new Set<() => void>();

  const onChange = () => {
    cachedSnapshot = compute();
    hasSnapshot = true;
    for (const listener of listeners) listener();
  };

  const ensureBus = () => {
    if (cachedFn === window.matchMedia) return;
    for (const query of activeQueries) query.removeEventListener("change", onChange);
    cachedFn = window.matchMedia;
    activeQueries = queries.map((query) => window.matchMedia(query));
    for (const query of activeQueries) query.addEventListener("change", onChange);
    cachedSnapshot = compute();
    hasSnapshot = true;
  };

  const subscribe = (notify: () => void) => {
    ensureBus();
    listeners.add(notify);
    return () => {
      listeners.delete(notify);
      if (listeners.size === 0) {
        for (const query of activeQueries) query.removeEventListener("change", onChange);
        activeQueries = [];
        cachedFn = null;
        cachedSnapshot = undefined;
        hasSnapshot = false;
      }
    };
  };

  const snapshot = (): T => {
    ensureBus();
    return hasSnapshot ? cachedSnapshot! : compute();
  };

  return { subscribe, snapshot };
}

const widthBus = createMediaBus<LayoutWidth>([PHONE, SMALL, WIDE, XWIDE], () => {
  if (window.matchMedia(PHONE).matches) return "phone";
  if (window.matchMedia(SMALL).matches) return "small";
  if (window.matchMedia(XWIDE).matches) return "xwide";
  return window.matchMedia(WIDE).matches ? "wide" : "medium";
});

/** Reads the layout live. The side panel docks only on wide and xwide; see `isWide`. */
export function useLayoutWidth(): LayoutWidth {
  return useSyncExternalStore(widthBus.subscribe, widthBus.snapshot);
}

/** A viewport media query, kept live across window resizes. */
export function useMediaQuery(query: string): boolean {
  const subscribeQuery = useCallback((notify: () => void) => {
    const list = window.matchMedia(query);
    list.addEventListener("change", notify);
    return () => list.removeEventListener("change", notify);
  }, [query]);
  return useSyncExternalStore(subscribeQuery, () => window.matchMedia(query).matches, () => false);
}

/** The first width where Settings shows its docked sidebar rail alongside the main pane. */
export const SETTINGS_WIDE_FROM = 768;

/** Active root CSS `zoom` factor (`1` when unscaled). */
export function rootZoomScale(): number {
  if (typeof document === "undefined") return 1;
  const root = document.documentElement;
  const raw = root.style.getPropertyValue("zoom").trim() || getComputedStyle(root).getPropertyValue("zoom").trim();
  const parsed = !raw || raw === "normal" ? 1 : raw.endsWith("%") ? Number.parseFloat(raw) / 100 : Number.parseFloat(raw);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 1;
}

/** True when Settings has >= 768 local (pre-zoom) CSS px, matching ResizeObserver on `.settings-page`. */
export function isSettingsWide(): boolean {
  return typeof window === "undefined" || window.innerWidth / rootZoomScale() >= SETTINGS_WIDE_FROM;
}

/** Live subscription to `isSettingsWide()` across resizes, media changes, and root CSS `zoom` changes. */
export function useSettingsWide(): boolean {
  const subscribe = useCallback((notify: () => void) => {
    if (typeof window === "undefined") return () => undefined;
    const mq = typeof window.matchMedia === "function" ? window.matchMedia(`(min-width: ${SETTINGS_WIDE_FROM}px)`) : null;
    mq?.addEventListener("change", notify);
    window.addEventListener("resize", notify);
    const observer = typeof MutationObserver === "function" ? new MutationObserver(notify) : null;
    observer?.observe(document.documentElement, { attributes: true, attributeFilter: ["style"] });
    return () => {
      mq?.removeEventListener("change", notify);
      window.removeEventListener("resize", notify);
      observer?.disconnect();
    };
  }, []);
  return useSyncExternalStore(subscribe, isSettingsWide, () => true);
}

/** Sidebar, thread and side panel all docked. */
export const isWide = (layout: LayoutWidth) => layout === "wide" || layout === "xwide";

/** The side panel floats over the right of the thread, under its header, and does not move it. */
export const panelOverlays = (layout: LayoutWidth) => layout === "small" || layout === "medium";

const reducedMotion = "(prefers-reduced-motion: reduce)";
const motionBus = createMediaBus<boolean>([reducedMotion], () => window.matchMedia(reducedMotion).matches);

export function usePrefersReducedMotion(): boolean {
  return useSyncExternalStore(motionBus.subscribe, motionBus.snapshot);
}
