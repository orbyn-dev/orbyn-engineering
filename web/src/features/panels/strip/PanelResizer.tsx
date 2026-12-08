import { useEffect, useRef, useState } from "react";
import { useUi } from "../../../product/state/ui";
import { setPageResizing, type PanelDrag } from "./panelDrag";
import { clampPanelWidth, dragPanelWidth, PANEL_DEFAULT, snapPoints } from "./panelWidth";

/**
 * The panel's left edge. Dragging it resizes the panel, snapping to 380, 520 or 720 px within 12 px
 * and staying between 320 px and 60% of the window; a pill shows the width and faint ticks mark the
 * snap points while it moves. Double click returns to 380 px. The width is saved when the drag ends.
 */
export function PanelResizer({ drawer = false }: { drawer?: boolean }) {
  const setWidth = useUi((state) => state.setPanelWidth);
  const layoutKey = useUi((state) => state.layoutKey);
  const [dragging, setDragging] = useState<number | null>(null);
  const drag = useRef<PanelDrag | null>(null);
  // What the panel renders for a thread's width: the same rule as its style, so a restore never differs from a render.
  const widthOf = (panelWidth: number | null) => {
    const width = panelWidth ?? (drawer ? undefined : PANEL_DEFAULT);
    return width === undefined ? "" : `${width}px`;
  };
  const widthOfRef = useRef(widthOf);
  widthOfRef.current = widthOf;

  /** Lets go of the pointer and clears the drag's marks on the page and the panel. */
  const release = (active: PanelDrag) => {
    drag.current = null;
    delete active.panel.dataset.resizing;
    setPageResizing(false);
    if (active.handle.hasPointerCapture?.(active.pointerId)) active.handle.releasePointerCapture(active.pointerId);
  };

  // A drag cut short by the handle unmounting or the thread changing must not keep selection,
  // capture or a width that belongs to another thread's layout.
  useEffect(() => () => {
    const active = drag.current;
    if (!active) return;
    release(active);
    setDragging(null);
    const current = useUi.getState();
    if (current.layoutKey !== active.layoutKey) {
      active.panel.style.width = widthOfRef.current(current.panelWidth);
    } else if (active.writtenWidth !== null && active.panel.style.width === active.writtenWidth) {
      active.panel.style.width = active.startWidth;
    }
  }, [layoutKey]);

  const stop = (pointerId: number) => {
    const active = drag.current;
    if (!active || active.pointerId !== pointerId) return;
    release(active);
    setDragging(null);
    const current = useUi.getState();
    if (current.layoutKey === active.layoutKey) setWidth(active.current);
    else active.panel.style.width = widthOfRef.current(current.panelWidth);
  };

  return (
    <>
      <div
        className="panel-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize panel"
        title="Drag to resize"
        onDoubleClick={() => setWidth(PANEL_DEFAULT)}
        onPointerDown={(event) => {
          if (event.button !== 0 || drag.current) return;
          const panel = event.currentTarget.parentElement;
          if (!panel) return;
          // Without this the drag selects the text it passes over.
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          setPageResizing(true);
          const current = clampPanelWidth(panel.getBoundingClientRect().width, window.innerWidth);
          panel.dataset.resizing = "";
          drag.current = {
            panel,
            handle: event.currentTarget,
            pointerId: event.pointerId,
            right: panel.getBoundingClientRect().right,
            layoutKey,
            startWidth: panel.style.width,
            writtenWidth: null,
            current,
          };
          setDragging(current);
        }}
        onPointerMove={(event) => {
          const active = drag.current;
          if (!active || active.pointerId !== event.pointerId || useUi.getState().layoutKey !== active.layoutKey) return;
          active.current = dragPanelWidth(active.right - event.clientX, window.innerWidth);
          active.writtenWidth = `${active.current}px`;
          active.panel.style.width = active.writtenWidth;
          setDragging(active.current);
        }}
        onPointerUp={(event) => stop(event.pointerId)}
        onPointerCancel={(event) => stop(event.pointerId)}
        onLostPointerCapture={(event) => stop(event.pointerId)}
      />
      {dragging === null ? null : (
        <>
          {snapPoints(window.innerWidth)
            .filter((point) => point !== dragging)
            .map((point) => (
              <span key={point} className="panel-tick" style={{ right: point }} aria-hidden>
                <i>{point}</i>
              </span>
            ))}
          <span className="panel-width" role="status">
            {dragging} px
          </span>
        </>
      )}
    </>
  );
}
