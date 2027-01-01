import { useRef, useState } from "react";
import { PaneSplitter } from "../../ui/native";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../state/ui";

const MIN_WIDTH = 180;
const MAX_WIDTH = 420;
const clampWidth = (width: number) =>
  Number.isFinite(width) ? Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.round(width))) : DEFAULT_SIDEBAR_WIDTH;

/** Resizes live through a CSS variable; the preference saves when the drag ends. */
export function SidebarRail() {
  const width = useUi((state) => state.sidebarWidth);
  const setWidth = useUi((state) => state.setSidebarWidth);
  const resetWidth = useUi((state) => state.resetSidebarWidth);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const draggingRef = useRef(false);
  const unclamped = useRef(clampWidth(width));
  const latest = useRef(clampWidth(width));
  const currentWidth = dragWidth ?? clampWidth(width);
  const preview = (next: number) =>
    document.querySelector<HTMLElement>(".shell")?.style.setProperty("--sidebar-w", `${next}px`);

  return (
    <div
      className="sidebar-rail-wrap"
      onDoubleClick={() => {
        draggingRef.current = false;
        resetWidth();
        unclamped.current = DEFAULT_SIDEBAR_WIDTH;
        latest.current = DEFAULT_SIDEBAR_WIDTH;
        setDragWidth(null);
        preview(DEFAULT_SIDEBAR_WIDTH);
      }}
    >
      <PaneSplitter
        orientation="vertical"
        label="Resize sidebar"
        title="Drag to resize"
        className="sidebar-rail"
        value={currentWidth}
        min={MIN_WIDTH}
        max={MAX_WIDTH}
        valueText={`${currentWidth} px`}
        onDelta={(px) => {
          const base = draggingRef.current ? unclamped.current : clampWidth(width);
          draggingRef.current = true;
          unclamped.current = base + px;
          latest.current = clampWidth(unclamped.current);
          setDragWidth(latest.current);
          preview(latest.current);
        }}
        onResizeEnd={() => {
          const next = draggingRef.current ? latest.current : clampWidth(width);
          draggingRef.current = false;
          unclamped.current = next;
          setDragWidth(null);
          setWidth(next);
        }}
      />
    </div>
  );
}
