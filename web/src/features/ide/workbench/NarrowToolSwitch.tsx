import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { viewportBounds } from "../../../ui/usePopover";
import { readStoredThreadDockWidth } from "../chrome/chromeTypes";
import { useIdeMode } from "../ideModeStore";
import type { Tool } from "../session/codeSession";
import { clampSidebarWidth } from "./tabUtils";
import "./narrowToolSwitch.css";

export const CODE_RAIL_WIDTH = 45;
export const DOCK_SPLITTER_WIDTH = 1;
export const MIN_EDITOR_WIDTH_WITH_TOOL = 200;
export const COMPACT_DESKTOP_WIDTH = 1200;

const NARROW_TOOLS = [
  ["Explorer", "Files"],
  ["Search", "Search"],
  ["Source Control", "Changes"],
] as const;

export function NarrowToolSwitch({ tool, onPick }: { tool: Tool; onPick(tool: Tool): void }) {
  const handleKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let nextIdx = -1;
    if (event.key === "ArrowRight") nextIdx = (index + 1) % NARROW_TOOLS.length;
    else if (event.key === "ArrowLeft") nextIdx = (index + NARROW_TOOLS.length - 1) % NARROW_TOOLS.length;
    else if (event.key === "Home") nextIdx = 0;
    else if (event.key === "End") nextIdx = NARROW_TOOLS.length - 1;
    if (nextIdx < 0) return;
    const nextTool = NARROW_TOOLS[nextIdx]?.[0];
    if (!nextTool) return;
    event.preventDefault();
    onPick(nextTool);
    event.currentTarget.closest('[role="tablist"]')?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[nextIdx]?.focus();
  };

  return (
    <div className="code-narrow-tool-switch" role="tablist" aria-label="Workspace tool">
      {NARROW_TOOLS.map(([value, label], index) => {
        const selected = tool === value;
        return (
          <button
            key={value}
            type="button"
            role="tab"
            className="code-narrow-tool-tab"
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            onKeyDown={(event) => handleKeyDown(event, index)}
            onClick={() => onPick(value)}
          >
            {label}
          </button>
        );
      })}
    </div>
  );
}

function isCompactDesktopViewport(): boolean {
  if (typeof window === "undefined") return false;
  const { scale, width } = viewportBounds();
  if (scale !== 1) return width < COMPACT_DESKTOP_WIDTH;
  return typeof window.matchMedia === "function" && window.matchMedia("(max-width: 1199px)").matches;
}

/** Auto-collapses the secondary IDE tool pane on initial mount or when entering compact desktop (<1200px scaled). */
export function useCompactDesktopCollapse(narrow: boolean, onCollapse: () => void, uiSize?: number) {
  const [compact, setCompact] = useState(isCompactDesktopViewport);
  useEffect(() => {
    if (typeof window === "undefined") return;
    const sync = () => setCompact(isCompactDesktopViewport());
    sync();
    const mq = typeof window.matchMedia === "function" ? window.matchMedia("(max-width: 1199px)") : null;
    mq?.addEventListener("change", sync);
    window.addEventListener("resize", sync);
    return () => {
      mq?.removeEventListener("change", sync);
      window.removeEventListener("resize", sync);
    };
  }, [uiSize]);
  const isCompactDesktop = !narrow && compact;
  const prevRef = useRef<boolean | null>(null);
  const collapseRef = useRef(onCollapse);
  collapseRef.current = onCollapse;
  useEffect(() => {
    const wasCompactDesktop = prevRef.current;
    prevRef.current = isCompactDesktop;
    if (isCompactDesktop && wasCompactDesktop !== true) collapseRef.current();
  }, [isCompactDesktop]);
}

export interface PaneBudgetInput {
  narrow: boolean;
  threadDockOpen: boolean;
  dockedInShell: boolean;
  gridWidth: number;
  sidebarWidth: number;
  dockWidth: number;
  scaledViewportWidth: number;
}

export interface PaneBudgetResult {
  effectiveGridWidth: number;
  editorWidthWithTool: number;
  tooNarrowForSideBySideTool: boolean;
  canFitToolAndDock: boolean;
  toolOverlay: boolean;
}

/** Computes whether the tool sidebar, editor/diff, and docked Chat can sit side-by-side in local (zoom-scaled) px. */
export function evaluateWorkbenchPaneBudget(input: PaneBudgetInput): PaneBudgetResult {
  const fallbackGridWidth = Math.max(
    0,
    input.scaledViewportWidth - (input.threadDockOpen && input.dockedInShell ? input.dockWidth : 0),
  );
  const effectiveGridWidth = input.gridWidth > 0 ? input.gridWidth : fallbackGridWidth;
  const toolFootprint = CODE_RAIL_WIDTH + clampSidebarWidth(input.sidebarWidth) + 1;
  const editorWidthWithTool = effectiveGridWidth - toolFootprint;
  const tooNarrowForSideBySideTool = !input.narrow && editorWidthWithTool < MIN_EDITOR_WIDTH_WITH_TOOL;
  const widthWithDock = input.threadDockOpen ? effectiveGridWidth : Math.max(0, effectiveGridWidth - input.dockWidth);
  const canFitToolAndDock = !input.narrow && (widthWithDock - toolFootprint) >= MIN_EDITOR_WIDTH_WITH_TOOL;
  const toolOverlay = !input.narrow && !input.threadDockOpen && editorWidthWithTool < MIN_EDITOR_WIDTH_WITH_TOOL;
  return { effectiveGridWidth, editorWidthWithTool, tooNarrowForSideBySideTool, canFitToolAndDock, toolOverlay };
}

function measureVisibleDockWidth(): { dockedInShell: boolean; dockWidth: number } {
  const stored = readStoredThreadDockWidth() + DOCK_SPLITTER_WIDTH;
  if (typeof document === "undefined") return { dockedInShell: false, dockWidth: stored };
  const pane = document.querySelector<HTMLElement>(".ide-thread-pane:not([hidden])");
  if (!pane) return { dockedInShell: false, dockWidth: stored };
  const measured = pane.offsetWidth || pane.clientWidth;
  return { dockedInShell: true, dockWidth: measured > 0 ? measured + DOCK_SPLITTER_WIDTH : stored };
}

/**
 * Coordinates adjacent tool and Chat panes so neither crushes the editor/diff below a usable width
 * at scaled viewports (such as 900px at UI sizes 18/20), and recovers Chat when space returns.
 */
export function useWorkbenchPaneBudget({
  gridRef,
  narrow,
  toolVisible,
  diffActive,
  sidebarWidth,
  uiSize,
  onCollapseTool,
}: {
  gridRef: RefObject<HTMLDivElement | null>;
  narrow: boolean;
  toolVisible: boolean;
  diffActive: boolean;
  sidebarWidth: number;
  uiSize: number;
  onCollapseTool: () => void;
}): { toolOverlay: boolean } {
  const threadDockOpen = useIdeMode((s) => s.localDock === "docked");
  const setThreadDock = useIdeMode((s) => s.setThreadDock);
  const [gridWidth, setGridWidth] = useState(0);
  const [viewportWidth, setViewportWidth] = useState(() =>
    typeof window !== "undefined" ? viewportBounds().width : COMPACT_DESKTOP_WIDTH,
  );
  const autoCollapsedDockWidthRef = useRef<number | null>(null);
  const prevRef = useRef<{ narrow: boolean; toolVisible: boolean; threadDockOpen: boolean } | null>(null);
  const collapseToolRef = useRef(onCollapseTool);
  collapseToolRef.current = onCollapseTool;

  useEffect(() => {
    const el = gridRef.current;
    const syncViewport = () => setViewportWidth(viewportBounds().width);
    syncViewport();
    const syncGrid = () => { if (el) setGridWidth(el.clientWidth); };
    syncGrid();
    window.addEventListener("resize", syncViewport);
    const observer = el && typeof ResizeObserver !== "undefined" ? new ResizeObserver(syncGrid) : null;
    if (el && observer) observer.observe(el);
    return () => {
      window.removeEventListener("resize", syncViewport);
      observer?.disconnect();
    };
  }, [gridRef, uiSize]);

  const { dockedInShell, dockWidth: liveDockWidth } = measureVisibleDockWidth();
  const dockWidth = autoCollapsedDockWidthRef.current ?? liveDockWidth;
  const budget = evaluateWorkbenchPaneBudget({
    narrow,
    threadDockOpen,
    dockedInShell,
    gridWidth,
    sidebarWidth,
    dockWidth,
    scaledViewportWidth: viewportWidth,
  });

  useLayoutEffect(() => {
    const prev = prevRef.current;
    prevRef.current = { narrow, toolVisible, threadDockOpen };
    if (narrow) {
      if (autoCollapsedDockWidthRef.current !== null) {
        autoCollapsedDockWidthRef.current = null;
        setThreadDock("docked", { persist: false });
      }
      if (prev && !prev.narrow && toolVisible && diffActive) {
        collapseToolRef.current();
      }
      return;
    }

    const liveGridWidth = gridRef.current?.clientWidth || gridWidth;
    if (liveGridWidth > 0 && liveGridWidth !== gridWidth) setGridWidth(liveGridWidth);
    const liveBudget = evaluateWorkbenchPaneBudget({
      narrow,
      threadDockOpen,
      dockedInShell,
      gridWidth: liveGridWidth,
      sidebarWidth,
      dockWidth,
      scaledViewportWidth: viewportWidth,
    });

    const toolJustOpened = Boolean(prev && !prev.toolVisible && toolVisible);
    if (toolVisible && threadDockOpen && liveBudget.tooNarrowForSideBySideTool) {
      if (toolJustOpened) {
        autoCollapsedDockWidthRef.current = Math.max(liveDockWidth, readStoredThreadDockWidth() + DOCK_SPLITTER_WIDTH);
        setThreadDock("hidden", { persist: false });
      } else {
        autoCollapsedDockWidthRef.current = null;
        collapseToolRef.current();
      }
      return;
    }

    if (threadDockOpen) {
      autoCollapsedDockWidthRef.current = null;
    } else if (autoCollapsedDockWidthRef.current !== null && (!toolVisible || liveBudget.canFitToolAndDock)) {
      autoCollapsedDockWidthRef.current = null;
      setThreadDock("docked", { persist: false });
    }
  }, [narrow, toolVisible, diffActive, threadDockOpen, gridRef, gridWidth, dockedInShell, sidebarWidth, dockWidth, viewportWidth, liveDockWidth, setThreadDock]);

  useEffect(() => () => {
    if (autoCollapsedDockWidthRef.current !== null) {
      autoCollapsedDockWidthRef.current = null;
      useIdeMode.getState().setThreadDock("docked", { persist: false });
    }
  }, []);

  return { toolOverlay: budget.toolOverlay };
}
