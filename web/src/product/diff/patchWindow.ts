import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { Row } from "./diffModel";
import type { Hunk } from "./hunkModel";

/** Diffs with more visible items than this are windowed to the scroll viewport. */
export const VIRTUALIZE_THRESHOLD = 200;
/** Single-line diff row height in pixels (matches `.d2 .l { line-height: 24px }`). */
export const ROW_HEIGHT_ESTIMATE = 24;
/** Extra rows kept mounted above and below the viewport to avoid flashes while scrolling. */
export const OVERSCAN = 30;
/** Minimum scroll delta (in px) before recalculating the mounted slice. */
const SCROLL_QUANTUM = ROW_HEIGHT_ESTIMATE * 3;

export interface HunkLookup {
  /** Maps each row index (`row.at`) to its owning index in `hunks`, or `-1` before the first hunk. */
  readonly rowToHunk: Int32Array;
  /** Maps a hunk header's `row.at` to its index in `hunks`. */
  readonly headerToHunk: ReadonlyMap<number, number>;
}

/** Precomputes O(1) row -> hunk and header -> hunk lookups for a patch. */
export function buildHunkLookup(rowCount: number, hunks: readonly Hunk[]): HunkLookup {
  const rowToHunk = new Int32Array(rowCount).fill(-1);
  const headerToHunk = new Map<number, number>();
  for (let hi = 0; hi < hunks.length; hi += 1) {
    const start = hunks[hi]!.at;
    const end = hi + 1 < hunks.length ? hunks[hi + 1]!.at : rowCount;
    headerToHunk.set(start, hi);
    for (let r = start; r < end && r < rowCount; r += 1) {
      rowToHunk[r] = hi;
    }
  }
  return { rowToHunk, headerToHunk };
}

/** Precomputes O(1) `row.at` -> split pair index lookup for Split layout. */
export function buildSplitIndex(
  rowCount: number,
  pairs: readonly { left: Row | null; right: Row | null }[],
): Int32Array {
  const rowToSplit = new Int32Array(rowCount).fill(-1);
  for (let i = 0; i < pairs.length; i += 1) {
    const pair = pairs[i]!;
    if (pair.left && pair.left.at < rowCount) rowToSplit[pair.left.at] = i;
    if (pair.right && pair.right.at < rowCount) rowToSplit[pair.right.at] = i;
  }
  return rowToSplit;
}

/** Finds the nearest scroll container for the patch (`.x2main` in DiffPanel, or nearest scrollable ancestor). */
export function findScrollParent(element: HTMLElement | null): HTMLElement | null {
  if (!element) return null;
  const panelScroller = element.closest<HTMLElement>(".ide-diff-scroll, .x2main");
  if (panelScroller) return panelScroller;
  let node = element.parentElement;
  while (node && node !== document.body && node !== document.documentElement) {
    const { overflowY } = getComputedStyle(node);
    if (overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay") return node;
    node = node.parentElement;
  }
  return null;
}

function relativeScrollTop(root: HTMLElement, scroller: HTMLElement): number {
  const scrollerRect = scroller.getBoundingClientRect();
  if (scrollerRect.height === 0) return Math.max(0, scroller.scrollTop);
  const rootRect = root.getBoundingClientRect();
  const contentOffset = Math.max(0, rootRect.top - scrollerRect.top + scroller.scrollTop);
  return Math.max(0, scroller.scrollTop - contentOffset);
}

export interface PatchWindow {
  readonly measured: boolean;
  readonly windowed: boolean;
  readonly start: number;
  readonly end: number;
  readonly topHeight: number;
  readonly bottomHeight: number;
  /** Scrolls the viewport so `index` is mounted when virtualized. Returns true if it scrolled. */
  ensureIndexVisible(index: number): boolean;
}

/**
 * Scroll-driven row windowing for large diffs (> `VIRTUALIZE_THRESHOLD` items).
 * When the scroll container has no measured height (e.g. jsdom without layout), falls back
 * to rendering all items so unit tests without mocked viewport metrics work unchanged.
 */
export function usePatchWindow(root: RefObject<HTMLDivElement | null>, itemCount: number): PatchWindow {
  const [view, setView] = useState({ top: 0, height: 0, measured: false });
  const scrollerRef = useRef<HTMLElement | null>(null);

  const measure = useCallback(
    (force = false) => {
      const el = root.current;
      const scroller = scrollerRef.current ?? findScrollParent(el);
      if (!el || !scroller) {
        setView((prev) => (prev.measured ? prev : { top: 0, height: 0, measured: true }));
        return;
      }
      scrollerRef.current = scroller;
      const height = scroller.clientHeight;
      const top = height > 0 ? relativeScrollTop(el, scroller) : 0;
      setView((prev) => {
        if (
          !force
          && prev.measured
          && prev.height === height
          && (top === prev.top || (top > 0 && Math.abs(prev.top - top) < SCROLL_QUANTUM))
        ) {
          return prev;
        }
        return { top, height, measured: true };
      });
    },
    [root],
  );

  useLayoutEffect(() => {
    const el = root.current;
    const scroller = findScrollParent(el);
    scrollerRef.current = scroller;
    measure(true);
    if (!el || !scroller) return;
    const onScroll = () => measure(false);
    scroller.addEventListener("scroll", onScroll, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => measure(true));
    observer?.observe(scroller);
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      observer?.disconnect();
    };
  }, [root, measure]);

  useLayoutEffect(() => {
    measure(true);
  }, [itemCount, measure]);

  // On first commit the scroll host is still unmeasured. Mount only the overscan
  // until layout supplies its height, instead of creating and discarding every row.
  const windowed = (!view.measured || view.height > 0) && itemCount > VIRTUALIZE_THRESHOLD;
  const maxTop = Math.max(0, itemCount * ROW_HEIGHT_ESTIMATE - view.height);
  const effectiveTop = Math.max(0, Math.min(view.top, maxTop));
  const start = windowed ? Math.max(0, Math.min(itemCount, Math.floor(effectiveTop / ROW_HEIGHT_ESTIMATE) - OVERSCAN)) : 0;
  const end = windowed ? Math.min(itemCount, Math.ceil((effectiveTop + view.height) / ROW_HEIGHT_ESTIMATE) + OVERSCAN) : itemCount;
  const topHeight = windowed ? start * ROW_HEIGHT_ESTIMATE : 0;
  const bottomHeight = windowed ? Math.max(0, itemCount - end) * ROW_HEIGHT_ESTIMATE : 0;

  const ensureIndexVisible = useCallback(
    (index: number): boolean => {
      if (!windowed || index < 0 || index >= itemCount) return false;
      if (index >= start && index < end) return false;
      const el = root.current;
      const scroller = scrollerRef.current ?? findScrollParent(el);
      if (!el || !scroller || scroller.clientHeight <= 0) return false;
      const scrollerRect = scroller.getBoundingClientRect();
      const contentOffset =
        scrollerRect.height === 0
          ? 0
          : Math.max(0, el.getBoundingClientRect().top - scrollerRect.top + scroller.scrollTop);
      const targetTop = Math.max(0, contentOffset + index * ROW_HEIGHT_ESTIMATE - scroller.clientHeight / 2);
      scroller.scrollTop = targetTop;
      measure(true);
      return true;
    },
    [windowed, itemCount, start, end, root, measure],
  );

  return { measured: view.measured, windowed, start, end, topHeight, bottomHeight, ensureIndexVisible };
}

/**
 * Focuses the first element matching `selector` inside `root` once when `key` transitions
 * to a new non-null value. Scrolling a virtualized row out and back in with the same `key`
 * never steals focus from another element.
 */
export function useOneShotFocus(
  root: RefObject<HTMLElement | null>,
  key: string | null,
  selector: string,
  winStart: number,
  winEnd: number,
): void {
  const prevKey = useRef<string | null>(null);
  const pending = useRef(false);
  useEffect(() => {
    if (key !== prevKey.current) {
      prevKey.current = key;
      pending.current = key !== null;
    }
    if (!pending.current || key === null) return;
    const target = root.current?.querySelector<HTMLElement>(selector);
    if (target) {
      target.focus();
      pending.current = false;
    }
  }, [root, key, selector, winStart, winEnd]);
}

/** True when focus is inside `root` or dropped to `<body>` (never steals external focus). */
export function ownsPatchFocus(root: HTMLElement | null): boolean {
  const active = document.activeElement;
  return !active || active === document.body || Boolean(root?.contains(active));
}

/** Runs `update` synchronously and restores focus to the row's `.gut` button (or `root`). */
export function flushWithRowFocus(root: HTMLElement | null, rowAt: number | null, update: () => void, restore = true): void {
  const shouldRestore = restore && ownsPatchFocus(root);
  flushSync(update);
  if (!shouldRestore || !root) return;
  ((rowAt !== null ? root.querySelector<HTMLElement>(`[data-row="${rowAt}"] .gut`) : null) ?? root).focus();
}
