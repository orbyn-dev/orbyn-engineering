import { memo, type CSSProperties } from "react";
import { useUi } from "../../../product/state/ui";
import "./botFaces.css";
import "./botFacesReactions.css";
import { resolveBotReaction } from "./reactions";
import { useFaceMotion } from "./useFaceMotion";
import { motionPhase } from "./phase";
import {
  ROLE_META,
  type BotAnimMode,
  type BotFaceProps,
  type BotShape,
  type BotState,
} from "./types";

interface EyeRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const EYE_SPECS: Record<BotShape, { left: EyeRect; right: EyeRect; waitPad: { w: number; h: number }; crossR: number }> = {
  diamond: {
    left: { x: 24.2, y: 30.5, w: 4.4, h: 10 },
    right: { x: 35.4, y: 30.5, w: 4.4, h: 10 },
    waitPad: { w: 1.2, h: 0.8 },
    crossR: 3,
  },
  block: {
    left: { x: 23, y: 27.5, w: 4.8, h: 9.2 },
    right: { x: 36.2, y: 27.5, w: 4.8, h: 9.2 },
    waitPad: { w: 1.2, h: 0.8 },
    crossR: 3,
  },
  squircle: {
    left: { x: 23.6, y: 27.2, w: 4.6, h: 9.4 },
    right: { x: 35.8, y: 27.2, w: 4.6, h: 9.4 },
    waitPad: { w: 1.2, h: 0.8 },
    crossR: 3,
  },
  shield: {
    left: { x: 24.2, y: 26.5, w: 4.2, h: 7.5 },
    right: { x: 35.6, y: 26.5, w: 4.2, h: 7.5 },
    waitPad: { w: 1, h: 0.8 },
    crossR: 2.6,
  },
  hex: {
    left: { x: 23.8, y: 27.4, w: 4.5, h: 9.2 },
    right: { x: 35.7, y: 27.4, w: 4.5, h: 9.2 },
    waitPad: { w: 1.2, h: 0.8 },
    crossR: 3,
  },
  cloud: {
    left: { x: 23.8, y: 27.2, w: 4.5, h: 9.6 },
    right: { x: 35.7, y: 28.6, w: 4.5, h: 7.6 },
    waitPad: { w: 1.2, h: 0.8 },
    crossR: 3,
  },
};

function renderHeadShape(shape: BotShape, fill: string, eyeFill: string) {
  switch (shape) {
    case "diamond":
      return (
        <>
          <circle className="bf-crown" cx="32" cy="9.5" r="2.8" fill={fill} />
          <path
            className="bf-body"
            d="M26.8 17.7 C30 14.5 34 14.5 37.2 17.7 L49.8 30.3 C53 33.5 53 37.5 49.8 40.7 L37.2 53.3 C34 56.5 30 56.5 26.8 53.3 L14.2 40.7 C11 37.5 11 33.5 14.2 30.3 Z"
            fill={fill}
          />
          <path
            className="bf-sheen"
            d="M28.2 19.6 C30.6 17.2 33.4 17.2 35.8 19.6 L44.5 28.3"
            fill="none"
            stroke="rgba(255,255,255,.32)"
            strokeWidth={1.6}
            strokeLinecap="round"
          />
        </>
      );
    case "block":
      return (
        <>
          <path
            className="bf-body"
            d="M21 14 H28 L30 16.5 H34 L36 14 H43 L51 22 V42 L43 50 H21 L13 42 V22 Z"
            fill={fill}
            stroke={fill}
            strokeWidth={2}
            strokeLinejoin="round"
          />
          <path
            className="bf-sheen"
            d="M18 22 L22 18 H27"
            fill="none"
            stroke="rgba(255,255,255,.28)"
            strokeWidth={1.5}
            strokeLinecap="round"
          />
        </>
      );
    case "squircle":
      return (
        <>
          <path
            className="bf-body"
            d="M32 13 C44.5 13 51 19.5 51 32 C51 44.5 44.5 51 32 51 C19.5 51 13 44.5 13 32 C13 19.5 19.5 13 32 13 Z"
            fill={fill}
          />
          <circle className="bf-accent" cx="20.5" cy="20.5" r="1.9" fill="rgba(255,255,255,.78)" />
          <path
            className="bf-sheen"
            d="M25.5 17.3 C28 16.5 31 16.3 34.5 16.5"
            fill="none"
            stroke="rgba(255,255,255,.32)"
            strokeWidth={1.6}
            strokeLinecap="round"
          />
        </>
      );
    case "shield":
      return (
        <>
          <path
            className="bf-body"
            d="M14 21 C14 16.6 17.6 13 22 13 H42 C46.4 13 50 16.6 50 21 V32.5 C50 43.2 41.6 49.8 32 53 C22.4 49.8 14 43.2 14 32.5 Z"
            fill={fill}
          />
          <rect className="bf-visor" x="19" y="23.5" width="26" height="13.5" rx="6.75" fill="rgba(6,36,25,.28)" />
          <path
            className="bf-accent"
            d="M40.5 18.2 L42.3 20 L45.5 16.6"
            fill="none"
            stroke="rgba(255,255,255,.88)"
            strokeWidth={1.8}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "hex":
      return (
        <>
          <path
            className="bf-body"
            d="M29.4 14.3 C31 13.4 33 13.4 34.6 14.3 L46.9 21.4 C48.5 22.3 49.5 24 49.5 25.9 V38.1 C49.5 40 48.5 41.7 46.9 42.6 L34.6 49.7 C33 50.6 31 50.6 29.4 49.7 L17.1 42.6 C15.5 41.7 14.5 40 14.5 38.1 V25.9 C14.5 24 15.5 22.3 17.1 21.4 Z"
            fill={fill}
          />
          <path
            className="bf-sheen"
            d="M20.5 21.2 L29.2 16.2"
            fill="none"
            stroke="rgba(255,255,255,.32)"
            strokeWidth={1.6}
            strokeLinecap="round"
          />
          <path
            className="bf-accent"
            d="M40.2 21.4 L42 23.2 L45.2 19.8"
            fill="none"
            stroke={eyeFill}
            strokeOpacity={0.88}
            strokeWidth={1.8}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "cloud":
      return (
        <>
          <path
            className="bf-body"
            d="M32 13 C39.2 13 42.6 16.4 43.4 20.6 C47.6 21.4 51 24.8 51 32 C51 39.2 47.6 42.6 43.4 43.4 C42.6 47.6 39.2 51 32 51 C24.8 51 21.4 47.6 20.6 43.4 C16.4 42.6 13 39.2 13 32 C13 24.8 16.4 21.4 20.6 20.6 C21.4 16.4 24.8 13 32 13 Z"
            fill={fill}
          />
          <path
            className="bf-sheen"
            d="M21 20.5 C23.2 17.8 26.2 16.5 29.5 16.3"
            fill="none"
            stroke="rgba(255,255,255,.32)"
            strokeWidth={1.6}
            strokeLinecap="round"
          />
        </>
      );
  }
}

function renderEyes(shape: BotShape, state: BotState, eyeFill: string, variant: number) {
  const { left, right, waitPad, crossR } = EYE_SPECS[shape];
  if (state === "failed") {
    const drawCross = (rect: EyeRect) => {
      const cx = rect.x + rect.w / 2;
      const cy = rect.y + rect.h / 2;
      return `M${cx - crossR} ${cy - crossR} L${cx + crossR} ${cy + crossR} M${cx + crossR} ${cy - crossR} L${cx - crossR} ${cy + crossR}`;
    };
    return (
      <g className="bf-eyes">
        <path className="bf-eye-l" d={drawCross(left)} stroke={eyeFill} strokeWidth={2.5} strokeLinecap="round" fill="none" />
        <path className="bf-eye-r" d={drawCross(right)} stroke={eyeFill} strokeWidth={2.5} strokeLinecap="round" fill="none" />
      </g>
    );
  }

  const drawCapsule = (rect: EyeRect, side: "l" | "r") => {
    const w = state === "waiting" ? rect.w + waitPad.w : rect.w;
    const h = state === "waiting" ? rect.h + waitPad.h : rect.h;
    const x = state === "waiting" ? rect.x - waitPad.w / 2 : rect.x;
    const y = state === "waiting" ? rect.y - waitPad.h / 2 : rect.y;
    // Keep the role silhouette. Vary the visor cut and gaze for same-role teammates.
    const inset = variant === 1 ? 1.4 : variant === 2 && side === "r" ? 1 : 0;
    const shift = variant === 3 ? (side === "l" ? -1 : 1) : 0;
    return <rect className={`bf-eye-${side}`} x={x + shift} y={y + inset} width={w}
      height={h - 2 * inset} rx={variant === 3 ? 1 : w / 2} fill={eyeFill} />;
  };

  return (
    <g className="bf-eyes">
      {drawCapsule(left, "l")}
      {drawCapsule(right, "r")}
    </g>
  );
}

/** Original geometric Orbyn Bot Face avatar with soft pastel halo and calm GPU micro-animations. */
export const BotFace = memo(function BotFace({
  role,
  state = "idle",
  size = 40,
  shape,
  color,
  halo,
  animated,
  animMode,
  phaseSeed,
  activity,
  reaction,
  label,
  className,
}: BotFaceProps) {
  const botAnimations = useUi((ui) => ui.botAnimations);
  const botAnimMode = useUi((ui) => ui.botAnimMode);
  const showHalo = halo ?? size >= 24;
  const isAnimated = animated ?? (botAnimations && botAnimMode !== "off");
  const resolvedAnimMode: BotAnimMode = !isAnimated
    ? "off"
    : animMode ?? (botAnimMode === "expressive" ? "expressive" : "subtle");

  const resolvedReaction = resolveBotReaction(reaction);
  const root = useFaceMotion(
    isAnimated && resolvedAnimMode !== "off" && size > 24,
    state,
    reaction,
    size > 24,
  );
  const meta = role === "custom" ? null : ROLE_META[role];
  const resolvedShape: BotShape = role === "custom" ? (shape ?? "squircle") : meta!.shape;
  const headFill = color ?? (meta ? meta.colorVar : "var(--color-primary)");
  const eyeFill = meta ? meta.eyeVar : color ? "var(--bot-eye-light)" : "var(--color-onAccent)";

  const variant = phaseSeed ? Math.round(motionPhase(phaseSeed) * 100) % 4 : 0;
  const rootStyle = {
    "--bf-phase": String(motionPhase(`${role}:${phaseSeed ?? label ?? ""}`)),
    ...(color !== undefined || role === "custom"
      ? {
          "--bf-color": headFill,
          "--bf-halo": `color-mix(in srgb, ${headFill} 14%, transparent)`,
        }
      : {}),
  } as CSSProperties;

  return (
    <span
      ref={root}
      className={className ? `bf-root ${className}` : "bf-root"}
      data-role={role}
      data-state={state}
      data-activity={state === "working" ? activity : undefined}
      data-size={size}
      data-halo={showHalo ? "true" : "false"}
      data-animated={isAnimated ? "true" : "false"}
      data-anim-mode={resolvedAnimMode}
      style={rootStyle}
      aria-hidden={label ? undefined : true}
      role={label ? "img" : undefined}
      aria-label={label || undefined}
    >
      {showHalo ? <span className="bf-halo" aria-hidden="true" /> : null}
      <span className="bf-head">
        <svg className="bf-svg" viewBox="0 0 64 64" width={size} height={size} aria-hidden="true">
          <g className="bf-shell">
            {renderHeadShape(resolvedShape, headFill, eyeFill)}
            {renderEyes(resolvedShape, state, eyeFill, variant)}
            {resolvedReaction?.kind === "verified" && state === "idle" ? (
              <path className="bf-smile" d={resolvedShape === "diamond" ? "M27 42Q32 47 37 42" : "M27 39Q32 44 37 39"}
                fill="none" stroke={eyeFill} strokeWidth={2} strokeLinecap="round" />
            ) : null}
          </g>
        </svg>
      </span>
    </span>
  );
});
