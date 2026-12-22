import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties, type JSX } from "react";
import { fetchOverlayState, subscribeDesktopOverlay } from "./overlayBridge";
import {
  PRE_CLICK_RIPPLE_DURATION_MS,
  applyOverlayCommand,
  applyOverlayMode,
  computeAnswerCardPos,
  computeArrowMidpoint,
  computeLabelPlacement,
  computeLandmarkBadgePos,
  createEmptyOverlayState,
  hasActiveAnnotations,
  removeRipple,
  type DesktopOverlayCommand,
  type OverlayMode,
  type OverlayState,
  type ViewportSize,
} from "./overlayModel";
import "./overlay.css";

export interface DesktopOverlayViewProps {
  /** Optional initial state for testing, Storybook, or static preview. */
  initialState?: OverlayState;
  /** Optional controlled sequence of commands applied deterministically. */
  commands?: readonly DesktopOverlayCommand[];
  /** Optional mode override ("guide_only" | "controlled"). */
  mode?: OverlayMode | null;
  /** Disable runtime Tauri event listener (e.g. for isolated previews). */
  disableTauriBridge?: boolean;
  /** Duration in ms before pre-click ripples auto-expire. Defaults to 350ms. */
  rippleDurationMs?: number;
}

const MODE_LABELS: Record<OverlayMode, string> = {
  guide_only: "Guide only",
  controlled: "Controlled",
};

function readViewport(): ViewportSize {
  if (typeof window === "undefined") {
    return { width: 1280, height: 800 };
  }
  return {
    width: window.innerWidth || 1280,
    height: window.innerHeight || 800,
  };
}

function buildStateFromProps(
  initialState: OverlayState | undefined,
  commands: readonly DesktopOverlayCommand[] | undefined,
  mode: OverlayMode | null | undefined,
): OverlayState {
  let state = initialState ?? createEmptyOverlayState(mode ?? null);
  if (mode !== undefined && initialState === undefined) {
    state = applyOverlayMode(state, mode);
  }
  if (commands && commands.length > 0) {
    const now = Date.now();
    for (const cmd of commands) {
      state = applyOverlayCommand(state, cmd, now);
    }
  }
  return state;
}

export function DesktopOverlayView({
  initialState,
  commands,
  mode,
  disableTauriBridge = false,
  rippleDurationMs = PRE_CLICK_RIPPLE_DURATION_MS,
}: DesktopOverlayViewProps): JSX.Element {
  const markerId = useId();
  const [viewport, setViewport] = useState<ViewportSize>(() => readViewport());
  const [state, setState] = useState<OverlayState>(() =>
    buildStateFromProps(initialState, commands, mode),
  );
  const rippleTimersRef = useRef<Map<number, number>>(new Map());

  const clearAllRippleTimers = useCallback(() => {
    for (const timer of rippleTimersRef.current.values()) {
      window.clearTimeout(timer);
    }
    rippleTimersRef.current.clear();
  }, []);

  // Re-apply controlled props when `commands` or `initialState` changes.
  useEffect(() => {
    if (commands === undefined && initialState === undefined) return;
    clearAllRippleTimers();
    setState(buildStateFromProps(initialState, commands, mode));
  }, [commands, initialState, mode, clearAllRippleTimers]);

  // Keep viewport bounds synced so labels never clip off-screen.
  useEffect(() => {
    if (typeof window === "undefined") return;
    const onResize = () => setViewport(readViewport());
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  // Subscribe to Tauri runtime overlay events when enabled, then hydrate any pre-mount state.
  useEffect(() => {
    if (disableTauriBridge) return;
    let cancelled = false;
    let receivedLiveEvent = false;

    const unlisten = subscribeDesktopOverlay({
      onCommand: (cmd) => {
        receivedLiveEvent = true;
        if (cmd.kind === "clear") {
          clearAllRippleTimers();
        }
        setState((prev) => applyOverlayCommand(prev, cmd, Date.now()));
      },
      onMode: (nextMode) => {
        receivedLiveEvent = true;
        setState((prev) => applyOverlayMode(prev, nextMode));
      },
    });

    if (commands === undefined && initialState === undefined) {
      void fetchOverlayState().then((snapshot) => {
        if (cancelled || receivedLiveEvent || !snapshot) return;
        setState((prev) => {
          let next = snapshot.mode !== undefined ? applyOverlayMode(prev, snapshot.mode) : prev;
          const now = Date.now();
          for (const cmd of snapshot.commands) {
            next = applyOverlayCommand(next, cmd, now);
          }
          return next;
        });
      });
    }

    return () => {
      cancelled = true;
      unlisten();
    };
  }, [disableTauriBridge, commands, initialState, clearAllRippleTimers]);

  // Schedule auto-cleanup for each active pre-click ripple after `rippleDurationMs`.
  useEffect(() => {
    const timers = rippleTimersRef.current;
    const activeIds = new Set(state.ripples.map((r) => r.id));

    for (const [id, timer] of timers.entries()) {
      if (!activeIds.has(id)) {
        window.clearTimeout(timer);
        timers.delete(id);
      }
    }

    for (const ripple of state.ripples) {
      if (timers.has(ripple.id)) continue;
      const timer = window.setTimeout(() => {
        timers.delete(ripple.id);
        setState((prev) => removeRipple(prev, ripple.id));
      }, rippleDurationMs);
      timers.set(ripple.id, timer);
    }
  }, [state.ripples, rippleDurationMs]);

  // Clean up any pending timers on unmount.
  useEffect(() => clearAllRippleTimers, [clearAllRippleTimers]);

  const effectiveMode = mode !== undefined ? mode : state.mode;
  const annotationsActive = hasActiveAnnotations(state);

  const rippleStyle = useMemo(
    () => ({ "--overlay-ripple-ms": `${rippleDurationMs}ms` }) as CSSProperties,
    [rippleDurationMs],
  );

  return (
    <div
      className="computer-overlay-canvas computer-overlay-root"
      data-testid="desktop-overlay-canvas"
      aria-live="polite"
      aria-atomic="false"
    >
      {annotationsActive && effectiveMode !== null ? (
        <div
          className="computer-overlay-mode-pill"
          data-testid="overlay-mode-pill"
          data-mode={effectiveMode}
        >
          <span className="computer-overlay-mode-dot" aria-hidden="true" />
          <span>{MODE_LABELS[effectiveMode]}</span>
        </div>
      ) : null}

      {state.landmarks.map((landmark) => {
        const badgePos = computeLandmarkBadgePos(landmark.rect, viewport);
        return (
          <div key={`landmark-${landmark.id}`} data-testid="overlay-landmark" data-landmark-id={landmark.id}>
            <div
              className="computer-overlay-landmark-ring"
              style={{
                left: landmark.rect.x,
                top: landmark.rect.y,
                width: landmark.rect.width,
                height: landmark.rect.height,
              }}
            />
            <div
              className="computer-overlay-landmark-badge"
              data-testid="overlay-landmark-badge"
              aria-label={landmark.label ? `${landmark.id}: ${landmark.label}` : `Landmark ${landmark.id}`}
              style={{ left: badgePos.x, top: badgePos.y }}
            >
              <span className="computer-overlay-landmark-num" aria-hidden="true">
                {landmark.id}
              </span>
              {landmark.label ? (
                <>
                  {" "}
                  <span className="computer-overlay-landmark-text" aria-hidden="true">
                    {landmark.label}
                  </span>
                </>
              ) : null}
            </div>
          </div>
        );
      })}

      {state.marks.map((mark) => {
        const labelPos = mark.label
          ? computeLabelPlacement(mark.rect, viewport, mark.label)
          : null;
        return (
          <div key={`mark-${mark.id}`} data-testid="overlay-mark">
            <div
              className="computer-overlay-mark-ring"
              style={{
                left: mark.rect.x,
                top: mark.rect.y,
                width: mark.rect.width,
                height: mark.rect.height,
              }}
            />
            {mark.label && labelPos ? (
              <div
                className="computer-overlay-label-pill"
                data-testid="overlay-mark-label"
                data-placement={labelPos.placement}
                style={{ left: labelPos.x, top: labelPos.y }}
              >
                {mark.label}
              </div>
            ) : null}
          </div>
        );
      })}

      {state.circles.map((circle) => {
        const diameter = circle.radius * 2;
        const boundingRect = {
          x: circle.x - circle.radius,
          y: circle.y - circle.radius,
          width: diameter,
          height: diameter,
        };
        const labelPos = circle.label
          ? computeLabelPlacement(boundingRect, viewport, circle.label)
          : null;
        return (
          <div key={`circle-${circle.id}`} data-testid="overlay-circle">
            <div
              className="computer-overlay-circle-ring"
              style={{
                left: boundingRect.x,
                top: boundingRect.y,
                width: diameter,
                height: diameter,
              }}
            />
            {circle.label && labelPos ? (
              <div
                className="computer-overlay-label-pill"
                data-testid="overlay-circle-label"
                data-placement={labelPos.placement}
                style={{ left: labelPos.x, top: labelPos.y }}
              >
                {circle.label}
              </div>
            ) : null}
          </div>
        );
      })}

      {state.answerCards.map((card) => {
        const pos = computeAnswerCardPos({ x: card.x, y: card.y }, viewport);
        return (
          <div
            key={`answer-card-${card.id}`}
            className="computer-overlay-answer-card"
            data-testid="overlay-answer-card"
            style={{ left: pos.x, top: pos.y }}
          >
            {card.title ? (
              <div className="computer-overlay-answer-title" data-testid="overlay-answer-title">
                {card.title}
              </div>
            ) : null}
            <div className="computer-overlay-answer-body" data-testid="overlay-answer-body">
              {card.body}
            </div>
          </div>
        );
      })}

      {state.arrows.length > 0 ? (
        <>
          <svg
            className="computer-overlay-arrows-svg"
            data-testid="overlay-arrows-svg"
            aria-hidden="true"
          >
            <defs>
              <marker
                id={markerId}
                viewBox="0 0 10 10"
                refX="8.5"
                refY="5"
                markerWidth="7"
                markerHeight="7"
                orient="auto"
              >
                <path d="M 0.5 1.2 L 9.2 5 L 0.5 8.8 z" fill="#D9381E" />
              </marker>
            </defs>
            {state.arrows.map((arrow) => (
              <g key={`arrow-${arrow.id}`} data-testid="overlay-arrow">
                <line
                  className="computer-overlay-arrow-halo"
                  x1={arrow.from.x}
                  y1={arrow.from.y}
                  x2={arrow.to.x}
                  y2={arrow.to.y}
                />
                <line
                  className="computer-overlay-arrow-line"
                  x1={arrow.from.x}
                  y1={arrow.from.y}
                  x2={arrow.to.x}
                  y2={arrow.to.y}
                  markerEnd={`url(#${markerId})`}
                />
                <circle
                  className="computer-overlay-arrow-origin"
                  cx={arrow.from.x}
                  cy={arrow.from.y}
                  r={3}
                />
              </g>
            ))}
          </svg>
          {state.arrows.map((arrow) => {
            if (!arrow.label) return null;
            const midpoint = computeArrowMidpoint(arrow.from, arrow.to, viewport, arrow.label);
            return (
              <div
                key={`arrow-label-${arrow.id}`}
                className="computer-overlay-label-pill computer-overlay-arrow-label"
                data-testid="overlay-arrow-label"
                style={{ left: midpoint.x, top: midpoint.y }}
              >
                {arrow.label}
              </div>
            );
          })}
        </>
      ) : null}

      {state.ripples.map((ripple) => (
        <div
          key={`ripple-${ripple.id}`}
          className="computer-overlay-ripple"
          data-testid="overlay-ripple"
          style={{ ...rippleStyle, left: ripple.x, top: ripple.y }}
          aria-hidden="true"
        >
          <span className="computer-overlay-ripple-ring" />
          <span className="computer-overlay-ripple-core" />
        </div>
      ))}
    </div>
  );
}
