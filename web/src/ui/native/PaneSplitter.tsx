import { useRef, useState, type JSX, type KeyboardEvent, type PointerEvent } from "react";

export interface PaneSplitterProps {
  orientation: "horizontal" | "vertical";
  onDelta: (px: number) => void;
  onResizeEnd?: () => void;
  label: string;
  step?: number;
  largeStep?: number;
  className?: string;
}

export function PaneSplitter({
  orientation,
  onDelta,
  onResizeEnd,
  label,
  step = 16,
  largeStep = 48,
  className,
}: PaneSplitterProps): JSX.Element {
  const [dragging, setDragging] = useState(false);
  const activePointer = useRef<{ id: number; last: number } | null>(null);

  const axisPos = (event: PointerEvent<HTMLDivElement>): number =>
    orientation === "vertical" ? event.clientX : event.clientY;

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || activePointer.current) return;
    event.preventDefault();
    try {
      event.currentTarget.setPointerCapture?.(event.pointerId);
    } catch {
      // Without capture a release outside the splitter could leave it stuck.
      return;
    }
    activePointer.current = { id: event.pointerId, last: axisPos(event) };
    setDragging(true);
  };

  const handlePointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const active = activePointer.current;
    if (!active || active.id !== event.pointerId) return;
    const next = axisPos(event);
    const delta = next - active.last;
    active.last = next;
    if (delta !== 0) onDelta(delta);
  };

  const finishDrag = (event: PointerEvent<HTMLDivElement>) => {
    const active = activePointer.current;
    if (!active || active.id !== event.pointerId) return;
    activePointer.current = null;
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture?.(event.pointerId);
    }
    setDragging(false);
    onResizeEnd?.();
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (activePointer.current) return;
    const amount = event.shiftKey ? largeStep : step;
    let delta = 0;
    if (orientation === "vertical") {
      if (event.key === "ArrowLeft") delta = -amount;
      else if (event.key === "ArrowRight") delta = amount;
    } else {
      if (event.key === "ArrowUp") delta = -amount;
      else if (event.key === "ArrowDown") delta = amount;
    }
    if (delta === 0) return;
    event.preventDefault();
    onDelta(delta);
    onResizeEnd?.();
  };

  const classes = className
    ? `native-pane-splitter native-pane-splitter-${orientation} ${className}`
    : `native-pane-splitter native-pane-splitter-${orientation}`;

  return (
    <div
      role="separator"
      aria-orientation={orientation}
      aria-label={label}
      tabIndex={0}
      className={classes}
      data-orientation={orientation}
      data-dragging={dragging ? "true" : undefined}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={finishDrag}
      onPointerCancel={finishDrag}
      onLostPointerCapture={finishDrag}
      onKeyDown={handleKeyDown}
    >
      <span className="native-pane-splitter-line" aria-hidden="true" />
      <span className="native-pane-splitter-pill" aria-hidden="true" />
    </div>
  );
}
