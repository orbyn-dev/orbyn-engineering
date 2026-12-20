import { useCallback, useSyncExternalStore } from "react";

/**
 * The window's layout, by width (Engineer Designs, "Window widths and layouts"):
 * - phone, under 600: one column; the sidebar has the page to itself on the home screen and is a
 *   full-screen sheet over any other page, and the side panel is a full-screen sheet too;
 * - small, 600 to 899: the sidebar is a drawer, the side panel an overlay;
 * - medium, 900 to 1159: the sidebar stays docked, the side panel is an overlay;
 * - wide, 1160 and up: sidebar, thread and side panel all docked;
 * - xwide, 1600 and up: the details card fits beside the panel as well.
 */
export type LayoutWidth = "phone" | "small" | "medium" | "wide" | "xwide";

/** The first width of each layout above phone. */
export const SMALL_FROM = 600;
export const MEDIUM_FROM = 900;
export const WIDE_FROM = 1160;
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
let cachedWidthFn: MatchMediaFn | null = null;
let widthQueries: MediaQueryList[] = [];
let widthSnapshot: LayoutWidth | null = null;
const widthListeners = new Set<() => void>();

const computeWidth = (): LayoutWidth => {
  if (window.matchMedia(PHONE).matches) return "phone";
  if (window.matchMedia(SMALL).matches) return "small";
  if (window.matchMedia(XWIDE).matches) return "xwide";
  return window.matchMedia(WIDE).matches ? "wide" : "medium";
};

const onWidthChange = () => {
  widthSnapshot = computeWidth();
  for (const listener of widthListeners) listener();
};

const ensureWidthBus = () => {
  if (cachedWidthFn === window.matchMedia) return;
  for (const query of widthQueries) query.removeEventListener("change", onWidthChange);
  cachedWidthFn = window.matchMedia;
  widthQueries = [PHONE, SMALL, WIDE, XWIDE].map((query) => window.matchMedia(query));
  for (const query of widthQueries) query.addEventListener("change", onWidthChange);
  widthSnapshot = computeWidth();
};

const subscribe = (notify: () => void) => {
  ensureWidthBus();
  widthListeners.add(notify);
  return () => {
    widthListeners.delete(notify);
    if (widthListeners.size === 0) {
      for (const query of widthQueries) query.removeEventListener("change", onWidthChange);
      widthQueries = [];
      cachedWidthFn = null;
      widthSnapshot = null;
    }
  };
};

const snapshot = (): LayoutWidth => {
  ensureWidthBus();
  return widthSnapshot!;
};

/** Reads the layout live. The side panel docks only on wide and xwide; see `isWide`. */
export function useLayoutWidth(): LayoutWidth {
  return useSyncExternalStore(subscribe, snapshot);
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

/** Sidebar, thread and side panel all docked. */
export const isWide = (layout: LayoutWidth) => layout === "wide" || layout === "xwide";

/** The side panel floats over the right of the thread, under its header, and does not move it. */
export const panelOverlays = (layout: LayoutWidth) => layout === "small" || layout === "medium";

const reducedMotion = "(prefers-reduced-motion: reduce)";

let cachedMotionFn: MatchMediaFn | null = null;
let motionQuery: MediaQueryList | null = null;
let motionSnapshot = false;
const motionListeners = new Set<() => void>();

const onMotionChange = () => {
  motionSnapshot = window.matchMedia(reducedMotion).matches;
  for (const listener of motionListeners) listener();
};

const ensureMotionBus = () => {
  if (cachedMotionFn === window.matchMedia) return;
  motionQuery?.removeEventListener("change", onMotionChange);
  cachedMotionFn = window.matchMedia;
  motionQuery = window.matchMedia(reducedMotion);
  motionQuery.addEventListener("change", onMotionChange);
  motionSnapshot = motionQuery.matches;
};

const subscribeMotion = (notify: () => void) => {
  ensureMotionBus();
  motionListeners.add(notify);
  return () => {
    motionListeners.delete(notify);
    if (motionListeners.size === 0) {
      motionQuery?.removeEventListener("change", onMotionChange);
      motionQuery = null;
      cachedMotionFn = null;
      motionSnapshot = false;
    }
  };
};

const snapshotMotion = (): boolean => {
  ensureMotionBus();
  return motionSnapshot;
};

export function usePrefersReducedMotion(): boolean {
  return useSyncExternalStore(subscribeMotion, snapshotMotion);
}
