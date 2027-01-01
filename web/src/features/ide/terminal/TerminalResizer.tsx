import { useRef, type KeyboardEvent } from "react";
import { PaneSplitter } from "../../../ui/native";

export const TERMINAL_HEIGHT_KEY = "orbyn.ide.terminalHeight";
export const TERMINAL_MIN_HEIGHT = 120;
export const TERMINAL_DEFAULT_HEIGHT = 240;
export const TERMINAL_MAX_RATIO = 0.72;

export function maxTerminalHeight(containerHeight?: number): number {
  return containerHeight && containerHeight > 0
    ? Math.max(TERMINAL_MIN_HEIGHT, Math.floor(containerHeight * TERMINAL_MAX_RATIO))
    : 560;
}

export function clampTerminalHeight(value: number, containerHeight?: number): number {
  const max = maxTerminalHeight(containerHeight);
  const target = Number.isFinite(value) ? Math.round(value) : TERMINAL_DEFAULT_HEIGHT;
  return Math.min(max, Math.max(TERMINAL_MIN_HEIGHT, target));
}

export function readStoredTerminalHeight(containerHeight?: number): number {
  try {
    const raw = window.localStorage.getItem(TERMINAL_HEIGHT_KEY);
    if (!raw) return TERMINAL_DEFAULT_HEIGHT;
    const parsed = Number(raw);
    if (!Number.isFinite(parsed)) return TERMINAL_DEFAULT_HEIGHT;
    if (containerHeight && containerHeight > 0) {
      return clampTerminalHeight(parsed, containerHeight);
    }
    return Math.max(TERMINAL_MIN_HEIGHT, Math.round(parsed));
  } catch {
    return TERMINAL_DEFAULT_HEIGHT;
  }
}

export function writeStoredTerminalHeight(height: number, containerHeight?: number): void {
  try {
    window.localStorage.setItem(
      TERMINAL_HEIGHT_KEY,
      String(clampTerminalHeight(height, containerHeight)),
    );
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

export interface TerminalResizerProps {
  height: number;
  min: number;
  max?: number;
  containerHeight?: number;
  onResize(next: number): void;
  onCommit(next: number): void;
  onReset(): void;
}

export function TerminalResizer({
  height,
  min,
  max,
  containerHeight,
  onResize,
  onCommit,
  onReset,
}: TerminalResizerProps) {
  const dragLatestRef = useRef<number | null>(null);

  const rawMax =
    containerHeight && containerHeight > 0
      ? Math.floor(containerHeight * TERMINAL_MAX_RATIO)
      : (max ?? maxTerminalHeight());
  const effectiveMax = Math.max(min, Number.isFinite(rawMax) ? Math.round(rawMax) : min);
  const clamp = (value: number) =>
    Math.min(effectiveMax, Math.max(min, Number.isFinite(value) ? Math.round(value) : TERMINAL_DEFAULT_HEIGHT));
  const current = clamp(height);

  const handleDelta = (delta: number) => {
    const base = dragLatestRef.current ?? current;
    const next = clamp(base - delta);
    dragLatestRef.current = next;
    onResize(next);
  };

  const handleResizeEnd = () => {
    const committed = dragLatestRef.current ?? current;
    dragLatestRef.current = null;
    onCommit(committed);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.altKey || event.metaKey || event.ctrlKey) return;
    let next: number | null = null;
    if (event.key === "Home") next = min;
    else if (event.key === "End") next = effectiveMax;
    else if (event.key === "Enter") {
      event.preventDefault();
      dragLatestRef.current = null;
      onReset();
      return;
    }
    if (next === null) return;
    event.preventDefault();
    dragLatestRef.current = null;
    onResize(next);
    onCommit(next);
  };

  return (
    <div
      className="term-resizer-host"
      onDoubleClick={onReset}
      onKeyDown={handleKeyDown}
    >
      <PaneSplitter
        orientation="horizontal"
        label="Resize terminal"
        className="term-resizer"
        value={current}
        min={min}
        max={effectiveMax}
        valueText={`${current} px`}
        onDelta={handleDelta}
        onResizeEnd={handleResizeEnd}
      />
    </div>
  );
}
