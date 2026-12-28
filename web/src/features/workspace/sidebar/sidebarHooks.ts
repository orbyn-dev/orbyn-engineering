import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { api, queryProjectScopes } from "../api";
import type { Project, ServerSettings } from "../../../api/types";
import type { ProjectGroupingMode } from "../../../generated/ProjectGroupingMode";
import type { ProjectScopeCatalog } from "../../../generated/ProjectScopeCatalog";
import { readKept, writeKept } from "../../../lib/keptData";
import { viewportBounds } from "../../../ui/usePopover";

/** True while Mod is held on its own, when number badges show on the first rows. */
export function useJumpHeld() {
  const [held, setHeld] = useState(false);
  useEffect(() => {
    const sync = (event: KeyboardEvent) =>
      setHeld((/mac/i.test(navigator.platform) ? event.metaKey : event.ctrlKey) && !event.shiftKey && !event.altKey);
    const clear = () => setHeld(false);
    window.addEventListener("keydown", sync);
    window.addEventListener("keyup", sync);
    window.addEventListener("blur", clear);
    return () => {
      window.removeEventListener("keydown", sync);
      window.removeEventListener("keyup", sync);
      window.removeEventListener("blur", clear);
    };
  }, []);
  return held;
}

const SETTINGS_KEY = "sidebar:settings";
const CATALOG_KEY = "sidebar:grouping-catalog";

export function useSidebarCatalog(
  list: Project[],
  projectFolders: boolean,
  projectGrouping: ProjectGroupingMode,
  projectGroupingOverrides: Record<string, ProjectGroupingMode>,
) {
  const groupingOverrides = useMemo(
    () =>
      Object.entries(projectGroupingOverrides)
        .filter(([id]) => list.some((project) => project.id === id))
        .map(([project_id, mode]) => ({ project_id, mode }))
        .sort((a, b) => a.project_id.localeCompare(b.project_id)),
    [list, projectGroupingOverrides],
  );

  // The polled project list gives `groupingOverrides` a new identity every few seconds; the
  // catalog is asked again only when its content changes.
  const overridesKey = JSON.stringify(groupingOverrides);
  // A renamed, added or re-iconed project changes the catalog's labels and members too.
  const projectsKey = list.map((project) => `${project.id}:${project.name}:${project.metadata_revision ?? ""}`).join("|");
  const catalogKey = `${CATALOG_KEY}:${projectFolders}:${projectGrouping}:${overridesKey}:${projectsKey}`;
  // A sidebar that mounts again (a drawer, reading mode) draws what it last read at once.
  const [settings, setSettings] = useState<ServerSettings | null>(() => readKept<ServerSettings>(SETTINGS_KEY) ?? null);
  const [groupingCatalog, setGroupingCatalog] = useState<ProjectScopeCatalog | null>(() => readKept<ProjectScopeCatalog>(catalogKey) ?? null);
  useEffect(() => {
    const abort = new AbortController();
    api.settings(abort.signal).then((read) => {
      writeKept(SETTINGS_KEY, read);
      setSettings(read);
    }, () => undefined);
    return () => abort.abort();
  }, []);
  const presets = useMemo(() => settings?.snooze_presets ?? [], [settings]);
  useEffect(() => {
    // Separate grouping with no overrides is one folder per project, which needs no catalog.
    if (!projectFolders || (projectGrouping === "separate" && overridesKey === "[]")) {
      setGroupingCatalog(null);
      return;
    }
    const abort = new AbortController();
    queryProjectScopes(
      { recipe: { mode: projectGrouping, overrides: JSON.parse(overridesKey) as typeof groupingOverrides } },
      abort.signal,
    ).then((read) => {
      writeKept(catalogKey, read);
      setGroupingCatalog(read);
    }, () => {
      if (!abort.signal.aborted) setGroupingCatalog(null);
    });
    return () => abort.abort();
  }, [overridesKey, projectsKey, projectFolders, projectGrouping, catalogKey]);
  return { presets, groupingCatalog };
}

/** Clicks on anything but a row drop the selection. */
export function useSelectionDismiss(selection: ReadonlySet<string>, setSelection: (next: ReadonlySet<string>) => void) {
  useEffect(() => {
    if (selection.size === 0) return;
    const clear = (event: PointerEvent) => {
      if (!(event.target as Element | null)?.closest?.("[data-thread-item], [data-menu-root]")) {
        setSelection(new Set());
      }
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelection(new Set());
    };
    document.addEventListener("pointerdown", clear);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", clear);
      document.removeEventListener("keydown", key);
    };
  }, [selection, setSelection]);
}

/** Keeps one stable callback-bag identity across renders so memoized rows do not re-render when only handlers close over fresh state. */
export function useStableActions<T extends { [K in keyof T]: (...args: never[]) => unknown }>(latest: T): T {
  const ref = useRef(latest);
  ref.current = latest;
  return useMemo(() => {
    const out = {} as T;
    for (const key of Object.keys(ref.current) as (keyof T)[]) {
      out[key] = ((...args: never[]) => ref.current[key](...args)) as T[keyof T];
    }
    return out;
  }, []);
}

const HOVER_DELAY_MS = 150;
const HIGHER_OVERLAY =
  'dialog[open], [aria-modal="true"]:not(.sidebar-drawer):not([data-closing]):not([inert]), [data-menu-root]:not([data-closing]):not([inert]), [data-popover-root]:not([data-closing]):not([inert])';
const OVERLAID_DRAWER = '.sidebar-drawer[aria-modal="true"], .shell[data-drawer="open"]';

/** Delayed hover/focus preview card state with menu suppression and desktop Escape dismissal. */
export function useRowHover(rowEl: RefObject<HTMLAnchorElement | null>, dragging: boolean) {
  const [hover, setHover] = useState<DOMRect | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const menuFromRow = useRef(false);
  const suppressed = useRef(false);

  const stop = useCallback(() => { clearTimeout(timer.current); timer.current = undefined; setHover(null); }, []);
  const dismissOnEscape = useCallback((event: KeyboardEvent | React.KeyboardEvent) => {
    suppressed.current = true;
    stop();
    if (!rowEl.current?.closest(OVERLAID_DRAWER)) { event.preventDefault(); event.stopPropagation(); }
  }, [rowEl, stop]);

  useEffect(() => () => clearTimeout(timer.current), []);
  useEffect(() => {
    if (!hover || dragging) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || document.querySelector(HIGHER_OVERLAY)) return;
      dismissOnEscape(event);
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [hover, dragging, dismissOnEscape]);

  const start = useCallback((rect: DOMRect) => {
    if (suppressed.current) return;
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      timer.current = undefined;
      if (!menuFromRow.current && !suppressed.current) setHover(rect);
    }, HOVER_DELAY_MS);
  }, []);

  return {
    hover,
    stop,
    onKeyDown: useCallback((event: React.KeyboardEvent) => {
      if (event.key === "Escape") {
        if (!dragging && !event.defaultPrevented && !event.nativeEvent.isComposing &&
          !document.querySelector(HIGHER_OVERLAY) && (hover !== null || timer.current !== undefined)) {
          dismissOnEscape(event);
        }
        return;
      }
      menuFromRow.current = false;
    }, [dragging, hover, dismissOnEscape]),
    onFocus: useCallback((event: React.FocusEvent<HTMLAnchorElement>) => {
      if (event.target === event.currentTarget) suppressed.current = false;
      if (event.currentTarget.matches(":focus-visible")) start(event.currentTarget.getBoundingClientRect());
    }, [start]),
    onBlur: useCallback(() => { suppressed.current = false; stop(); }, [stop]),
    onPointerEnter: useCallback((event: React.PointerEvent<HTMLAnchorElement>) => {
      menuFromRow.current = false;
      suppressed.current = false;
      start(event.currentTarget.getBoundingClientRect());
    }, [start]),
    onPointerLeave: useCallback(() => { suppressed.current = false; stop(); }, [stop]),
    onMenuOpen: useCallback(() => { menuFromRow.current = true; stop(); }, [stop]),
  };
}

const HOVER_EDGE = 8, HOVER_GAP = 4;

export interface HoverCardViewport { left?: number; top?: number; width: number; height: number }

/** Visible viewport rectangle in local CSS pixels, accounting for root CSS zoom and visual viewport magnification/pan. */
export function hoverCardViewport(): { viewport: Required<HoverCardViewport>; scale: number } {
  const bounds = viewportBounds(), vv = window.visualViewport;
  if (vv && Number.isFinite(vv.width) && vv.width > 0 && Number.isFinite(vv.height) && vv.height > 0) {
    return {
      viewport: {
        left: Math.max(0, vv.offsetLeft) / bounds.scale,
        top: Math.max(0, vv.offsetTop) / bounds.scale,
        width: Math.min(bounds.width, vv.width / bounds.scale),
        height: Math.min(bounds.height, vv.height / bounds.scale),
      },
      scale: bounds.scale,
    };
  }
  return { viewport: { left: 0, top: 0, width: bounds.width, height: bounds.height }, scale: bounds.scale };
}

/** Keep the thread hover card inside the visible viewport on both axes, falling back below/above the row on narrow or zoomed screens. */
export function placeHoverCard(
  anchor: Pick<DOMRect, "left" | "right" | "top" | "bottom">,
  viewport: HoverCardViewport,
  size?: { width: number; height: number },
): { left: number; top: number } {
  if (viewport.width <= 0 || viewport.height <= 0) return { left: anchor.right + HOVER_GAP, top: anchor.top };
  const originLeft = viewport.left ?? 0, originTop = viewport.top ?? 0;
  const minLeft = originLeft + HOVER_EDGE, minTop = originTop + HOVER_EDGE;
  const rightEdge = originLeft + viewport.width - HOVER_EDGE, bottomEdge = originTop + viewport.height - HOVER_EDGE;
  const cardWidth = Math.min(size?.width || 320, Math.max(0, viewport.width - HOVER_EDGE * 2));
  const cardHeight = Math.min(size?.height || 160, Math.max(0, viewport.height - HOVER_EDGE * 2));
  const maxLeft = Math.max(minLeft, rightEdge - cardWidth), maxTop = Math.max(minTop, bottomEdge - cardHeight);
  const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);
  const besideLeft = anchor.right + HOVER_GAP;
  if (besideLeft >= minLeft && besideLeft + cardWidth <= rightEdge) return { left: besideLeft, top: clamp(anchor.top, minTop, maxTop) };
  const belowTop = anchor.bottom + HOVER_GAP, aboveTop = anchor.top - HOVER_GAP - cardHeight;
  const top = belowTop >= minTop && belowTop + cardHeight <= bottomEdge ? belowTop : aboveTop >= minTop && aboveTop + cardHeight <= bottomEdge ? aboveTop : clamp(belowTop, minTop, maxTop);
  return { left: clamp(anchor.left, minLeft, maxLeft), top };
}

/** Tracks live hover-card placement and viewport-clamped max dimensions across resize, scroll, and visual zoom. */
export function useHoverCardLayout(
  cardRef: RefObject<HTMLDivElement | null>,
  anchor: DOMRect,
  anchorEl?: RefObject<HTMLElement | null>,
) {
  const compute = useCallback((el: HTMLDivElement | null) => {
    const { viewport, scale } = hoverCardViewport();
    const raw = anchorEl?.current?.getBoundingClientRect() ?? anchor;
    const rect = scale === 1 ? raw : { left: raw.left / scale, right: raw.right / scale, top: raw.top / scale, bottom: raw.bottom / scale };
    const size = el && el.offsetWidth > 0 && el.offsetHeight > 0 ? { width: el.offsetWidth, height: el.offsetHeight } : undefined;
    const pos = placeHoverCard(rect, viewport, size);
    return { left: pos.left, top: pos.top, maxWidth: Math.max(0, viewport.width - HOVER_EDGE * 2), maxHeight: Math.max(0, viewport.height - HOVER_EDGE * 2) };
  }, [anchor, anchorEl]);
  const [layout, setLayout] = useState(() => compute(null));
  const update = useCallback(() => {
    const next = compute(cardRef.current);
    setLayout((prev) => (prev.left === next.left && prev.top === next.top && prev.maxWidth === next.maxWidth && prev.maxHeight === next.maxHeight ? prev : next));
  }, [cardRef, compute]);
  useLayoutEffect(() => { update(); }, [update, layout.maxWidth, layout.maxHeight]);
  useEffect(() => {
    const vv = window.visualViewport, el = cardRef.current;
    const observer = typeof ResizeObserver === "undefined" || !el ? null : new ResizeObserver(update);
    if (el) observer?.observe(el);
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    vv?.addEventListener("resize", update);
    vv?.addEventListener("scroll", update);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
      vv?.removeEventListener("resize", update);
      vv?.removeEventListener("scroll", update);
    };
  }, [cardRef, update]);
  return layout;
}
