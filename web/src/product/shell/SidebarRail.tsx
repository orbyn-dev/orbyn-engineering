import { useEffect, useLayoutEffect, useRef } from "react";
import { PaneSplitter } from "../../ui/native";
import { useUi } from "../state/ui";
import { useSidebarWidth } from "./sidebarWidth";

const MIN_WIDTH = 180;
const MAX_WIDTH = 420;
const clampWidth = (width: number) => Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.round(width)));

/** Resizes live through a CSS variable; the preference saves when the drag ends. */
export function SidebarRail() {
  const width = useSidebarWidth();
  const setWidth = useUi((state) => state.setSidebarWidth);
  const resetWidth = useUi((state) => state.resetSidebarWidth);
  const wrapRef = useRef<HTMLDivElement>(null);
  const unclamped = useRef(width);
  const latest = useRef(width);
  const preview = (next: number) =>
    document.querySelector<HTMLElement>(".shell")?.style.setProperty("--sidebar-w", `${next}px`);

  useEffect(() => {
    unclamped.current = width;
    latest.current = width;
  }, [width]);

  useLayoutEffect(() => {
    const sep = wrapRef.current?.querySelector<HTMLElement>('[role="separator"]');
    if (!sep) return;
    sep.setAttribute("aria-valuenow", String(width));
    sep.setAttribute("aria-valuemin", String(MIN_WIDTH));
    sep.setAttribute("aria-valuemax", String(MAX_WIDTH));
    sep.setAttribute("title", "Drag to resize");
  }, [width]);

  return (
    <div ref={wrapRef} className="sidebar-rail-wrap" onDoubleClick={resetWidth}>
      <PaneSplitter
        orientation="vertical"
        label="Resize sidebar"
        className="sidebar-rail"
        onDelta={(px) => {
          unclamped.current += px;
          latest.current = clampWidth(unclamped.current);
          preview(latest.current);
        }}
        onResizeEnd={() => {
          const next = latest.current;
          unclamped.current = next;
          setWidth(next);
        }}
      />
    </div>
  );
}
