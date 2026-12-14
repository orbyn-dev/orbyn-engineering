import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";

export const TERMINAL_HEIGHT_KEY = "orbyn.ide.terminalHeight";
export const TERMINAL_MIN_HEIGHT = 120;
export const TERMINAL_DEFAULT_HEIGHT = 240;
export const TERMINAL_MAX_RATIO = 0.72;

export function clampTerminalHeight(value: number, containerHeight?: number): number {
  const max =
    containerHeight && containerHeight > 0
      ? Math.max(TERMINAL_MIN_HEIGHT, Math.floor(containerHeight * TERMINAL_MAX_RATIO))
      : 560;
  const target = Number.isFinite(value) ? Math.round(value) : TERMINAL_DEFAULT_HEIGHT;
  return Math.min(max, Math.max(TERMINAL_MIN_HEIGHT, target));
}

export function readStoredTerminalHeight(): number {
  try {
    const raw = window.localStorage.getItem(TERMINAL_HEIGHT_KEY);
    if (!raw) return TERMINAL_DEFAULT_HEIGHT;
    const parsed = Number(raw);
    if (!Number.isFinite(parsed)) return TERMINAL_DEFAULT_HEIGHT;
    return clampTerminalHeight(parsed);
  } catch {
    return TERMINAL_DEFAULT_HEIGHT;
  }
}

export function writeStoredTerminalHeight(height: number): void {
  try {
    window.localStorage.setItem(TERMINAL_HEIGHT_KEY, String(clampTerminalHeight(height)));
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

export interface TerminalResizerProps {
  height: number;
  min: number;
  max: number;
  onResize(next: number): void;
  onCommit(next: number): void;
  onReset(): void;
}

export function TerminalResizer({
  height,
  min,
  max,
  onResize,
  onCommit,
  onReset,
}: TerminalResizerProps) {
  const [dragging, setDragging] = useState(false);
  const dragRef = useRef<{
    pointerId: number;
    startY: number;
    startHeight: number;
    latest: number;
  } | null>(null);

  const clamp = (value: number) => Math.min(max, Math.max(min, Math.round(value)));
  const current = clamp(height);

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "mouse" && event.button !== 0) return;
    event.preventDefault();
    try {
      event.currentTarget.setPointerCapture?.(event.pointerId);
    } catch {
      // Synthetic pointer events in tests may not map to an active pointer id.
    }
    dragRef.current = {
      pointerId: event.pointerId,
      startY: event.clientY,
      startHeight: current,
      latest: current,
    };
    setDragging(true);
  };

  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const next = clamp(drag.startHeight + (drag.startY - event.clientY));
    drag.latest = next;
    onResize(next);
  };

  const finishDrag = (event: PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    dragRef.current = null;
    setDragging(false);
    try {
      if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
        event.currentTarget.releasePointerCapture(event.pointerId);
      }
    } catch {
      // Ignore capture release errors on synthetic events.
    }
    onCommit(drag.latest);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 48 : 16;
    let next: number | null = null;
    if (event.key === "ArrowUp") next = clamp(current + step);
    else if (event.key === "ArrowDown") next = clamp(current - step);
    else if (event.key === "Home") next = min;
    else if (event.key === "End") next = max;
    else if (event.key === "Enter") {
      event.preventDefault();
      onReset();
      return;
    }
    if (next === null) return;
    event.preventDefault();
    onResize(next);
    onCommit(next);
  };

  return (
    <div
      role="separator"
      aria-orientation="horizontal"
      aria-label="Resize terminal"
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={current}
      tabIndex={0}
      className="term-resizer"
      data-dragging={dragging || undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={finishDrag}
      onPointerCancel={finishDrag}
      onDoubleClick={onReset}
      onKeyDown={onKeyDown}
    >
      <span className="term-resizer-pill" aria-hidden="true" />
    </div>
  );
}
