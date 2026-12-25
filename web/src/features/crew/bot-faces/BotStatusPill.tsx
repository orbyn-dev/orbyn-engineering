import type { CSSProperties } from "react";
import { useUi } from "../../../product/state/ui";
import "./botFaces.css";
import { useFaceMotion } from "./useFaceMotion";
import { motionPhase } from "./phase";
import {
  DEFAULT_BOT_STATUS_LABEL,
  type BotAnimMode,
  type BotStatusPillProps,
} from "./types";

/** Elevated or compact sidebar status pill paired with BotFace state and optional role tint. */
export function BotStatusPill({
  state,
  role,
  label,
  compact = false,
  muted = false,
  animated,
  animMode,
  phaseSeed,
  className,
}: BotStatusPillProps) {
  const botAnimations = useUi((ui) => ui.botAnimations);
  const botAnimMode = useUi((ui) => ui.botAnimMode);
  const isAnimated = animMode !== "off" && (animated ?? (botAnimations && botAnimMode !== "off"));
  const resolvedAnimMode: BotAnimMode = !isAnimated
    ? "off"
    : animMode ?? (botAnimMode === "expressive" ? "expressive" : "subtle");
  const root = useFaceMotion(isAnimated && resolvedAnimMode !== "off", state);
  const text = label ?? DEFAULT_BOT_STATUS_LABEL[state];
  const style = {
    "--bf-phase": String(motionPhase(`${role ?? "custom"}:${phaseSeed ?? text}`)),
  } as CSSProperties;

  return (
    <span
      ref={root}
      className={className ? `bf-pill ${className}` : "bf-pill"}
      data-state={state}
      data-role={role}
      data-compact={compact ? "true" : "false"}
      data-muted={muted ? "true" : "false"}
      data-animated={isAnimated ? "true" : "false"}
      data-anim-mode={resolvedAnimMode}
      style={style}
    >
      {state === "compacting" ? (
        <span className="bf-pill-spin" aria-hidden="true" />
      ) : (
        <span className="bf-pill-dot" aria-hidden="true" />
      )}
      <span className="bf-pill-label">{text}</span>
    </span>
  );
}
