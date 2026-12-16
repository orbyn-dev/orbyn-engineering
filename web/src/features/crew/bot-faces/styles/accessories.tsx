import type { BotReaction, BotRole, BotState } from "../types";
import { resolveBotReaction } from "../reactions";

export type BabyMouthKind = "grin" | "open" | "tongue" | "o";

export interface ShadesGeometry {
  barX1: number;
  barX2: number;
  barY: number;
  barW: number;
  lx: number;
  rx: number;
  y: number;
  w: number;
  h: number;
  radius: number;
  glint: {
    lx1: number;
    ly1: number;
    lx2: number;
    ly2: number;
    rx1: number;
    ry1: number;
    rx2: number;
    ry2: number;
    strokeWidth: number;
  };
  rivets?: { lx: number; rx: number; y: number };
  frameFill?: string;
  rimStroke?: string;
  rimWidth?: number;
  defaultGlint?: string;
}

export interface BabyRenderContext {
  role: BotRole;
  state: BotState;
  color?: string;
  variant: number;
  reaction?: BotReaction;
}

export function defaultMouthKind(role: BotRole, fallback: BabyMouthKind = "grin"): BabyMouthKind {
  if (role === "designer") return "tongue";
  if (role === "reviewer") return "o";
  if (role === "qa") return "open";
  return fallback;
}

export function glintColorFor(role: BotRole, color?: string, fallback = "#ffffff"): string {
  if (role === "custom" && color) return color;
  if (role === "reviewer") return "#93c5fd";
  if (role === "qa") return "#4ade80";
  return fallback;
}

export function isCapRole(role: BotRole): boolean {
  return role === "builder" || role === "qa";
}

function lensCrossPath(x: number, y: number, w: number, h: number): string {
  const cx = x + w / 2;
  const cy = y + h / 2;
  const r = Math.min(w, h) * 0.24;
  return `M${cx - r} ${cy - r} L${cx + r} ${cy + r} M${cx + r} ${cy - r} L${cx - r} ${cy + r}`;
}

function lensCheckPath(x: number, y: number, w: number, h: number): string {
  const cx = x + w / 2;
  const cy = y + h / 2;
  return `M${cx - 3.6} ${cy + 0.3} L${cx - 0.8} ${cy + 3} L${cx + 3.8} ${cy - 2.6}`;
}

export function ReactiveMouth({
  state,
  defaultKind = "grin",
  reaction,
  cx = 32,
  cy = 44.5,
  strokeColor = "var(--bb-mouth)",
}: {
  state: BotState;
  defaultKind?: BabyMouthKind;
  reaction?: BotReaction;
  cx?: number;
  cy?: number;
  strokeColor?: string;
}) {
  if (state === "failed") {
    return (
      <path
        d={`M${cx - 4.2} ${cy + 1.5} Q${cx} ${cy - 2.2} ${cx + 4.2} ${cy + 1.5}`}
        fill="none"
        stroke={strokeColor}
        strokeWidth={2}
        strokeLinecap="round"
      />
    );
  }
  if (state === "thinking") {
    return <circle cx={cx + 1.5} cy={cy} r={2.3} fill={strokeColor} />;
  }
  if (state === "waiting") {
    return (
      <>
        <ellipse cx={cx} cy={cy + 0.5} rx={3.2} ry={3.6} fill={strokeColor} />
        <ellipse cx={cx} cy={cy + 2} rx={1.8} ry={1.3} fill="var(--bb-tongue-soft)" />
      </>
    );
  }
  if (resolveBotReaction(reaction)?.kind === "verified" || defaultKind === "open") {
    return (
      <>
        <path d={`M${cx - 5.3} ${cy - 1.3} Q${cx} ${cy + 6.3} ${cx + 5.3} ${cy - 1.3} Z`} fill={strokeColor} />
        <path d={`M${cx - 2.4} ${cy + 1.8} Q${cx} ${cy + 4.2} ${cx + 2.4} ${cy + 1.8}`} fill="var(--bb-tongue-soft)" />
      </>
    );
  }
  if (defaultKind === "tongue") {
    return (
      <>
        <path
          d={`M${cx - 4.8} ${cy - 0.8} Q${cx} ${cy + 3.2} ${cx + 4.8} ${cy - 0.8}`}
          fill="none"
          stroke={strokeColor}
          strokeWidth={2}
          strokeLinecap="round"
        />
        <path
          d={`M${cx + 0.2} ${cy + 1} C${cx + 0.2} ${cy + 5.6} ${cx + 4.8} ${cy + 5.6} ${cx + 4.8} ${cy + 0.6} Z`}
          fill="var(--bb-tongue)"
          stroke={strokeColor}
          strokeWidth={1.1}
        />
      </>
    );
  }
  if (defaultKind === "o") {
    return <circle cx={cx} cy={cy + 0.5} r={2.6} fill={strokeColor} />;
  }
  return (
    <path
      d={`M${cx - 4.8} ${cy - 0.6} Q${cx} ${cy + 3.6} ${cx + 4.8} ${cy - 0.6}`}
      fill="none"
      stroke={strokeColor}
      strokeWidth={2.1}
      strokeLinecap="round"
    />
  );
}

export function WayfarerShades({
  state,
  role,
  color,
  variant,
  reaction,
  geometry,
}: BabyRenderContext & { geometry: ShadesGeometry }) {
  const {
    barX1,
    barX2,
    barY,
    barW,
    lx,
    rx,
    y,
    w,
    h,
    radius,
    glint,
    rivets,
    frameFill = "var(--bb-shades)",
    rimStroke = "var(--bb-shades-rim)",
    rimWidth = 1.1,
    defaultGlint = "#ffffff",
  } = geometry;

  const isFailed = state === "failed";
  const isSuccess = !isFailed && resolveBotReaction(reaction)?.kind === "verified";
  const glintColor = glintColorFor(role, color, defaultGlint);
  const glintShift = variant === 1 ? 0.45 : variant === 2 ? -0.45 : variant === 3 ? 0.75 : 0;

  return (
    <g className="bf-eyes bb-shades">
      <g
        data-shades-failed={isFailed ? "true" : undefined}
        transform={isFailed ? "rotate(6 32 33) translate(0 1.4)" : undefined}
      >
        <path d={`M${barX1} ${barY} H${barX2}`} stroke={frameFill} strokeWidth={barW} strokeLinecap="round" />
        <rect x={lx} y={y} width={w} height={h} rx={radius} fill={frameFill} stroke={rimStroke} strokeWidth={rimWidth} />
        <rect x={rx} y={y} width={w} height={h} rx={radius} fill={frameFill} stroke={rimStroke} strokeWidth={rimWidth} />
        {rivets ? (
          <>
            <circle cx={rivets.lx} cy={rivets.y} r={1} fill="var(--bb-rivet)" />
            <circle cx={rivets.rx} cy={rivets.y} r={1} fill="var(--bb-rivet)" />
          </>
        ) : null}
        {isFailed ? (
          <>
            <path
              data-lens-mark="error"
              d={lensCrossPath(lx, y, w, h)}
              fill="none"
              stroke="#f87171"
              strokeWidth={2}
              strokeLinecap="round"
            />
            <path
              data-lens-mark="error"
              d={lensCrossPath(rx, y, w, h)}
              fill="none"
              stroke="#f87171"
              strokeWidth={2}
              strokeLinecap="round"
            />
          </>
        ) : isSuccess ? (
          <>
            <path
              data-lens-mark="success"
              d={lensCheckPath(lx, y, w, h)}
              fill="none"
              stroke="#4ade80"
              strokeWidth={2}
              strokeLinecap="round"
              strokeLinejoin="round"
            />
            <path
              data-lens-mark="success"
              d={lensCheckPath(rx, y, w, h)}
              fill="none"
              stroke="#4ade80"
              strokeWidth={2}
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </>
        ) : (
          <>
            <path
              className="bb-glint"
              d={`M${glint.lx1 + glintShift} ${glint.ly1} L${glint.lx2 + glintShift} ${glint.ly2}`}
              stroke={glintColor}
              strokeWidth={glint.strokeWidth}
              strokeLinecap="round"
            />
            <path
              className="bb-glint"
              d={`M${glint.rx1 + glintShift} ${glint.ry1} L${glint.rx2 + glintShift} ${glint.ry2}`}
              stroke={glintColor}
              strokeWidth={glint.strokeWidth}
              strokeLinecap="round"
            />
          </>
        )}
      </g>
    </g>
  );
}

export function CreamCap({
  reverse = false,
  mochi = false,
}: {
  reverse?: boolean;
  mochi?: boolean;
}) {
  if (mochi) {
    if (reverse) {
      return (
        <>
          <path d="M14 23 C16 11 48 11 50 23 Z" fill="var(--bb-cap)" stroke="var(--bb-mochi-stroke)" strokeWidth={1.8} />
          <path
            d="M8 21.5 C12 19 19 19.5 23 23 C18 25.2 11 25.2 8 21.5 Z"
            fill="var(--bb-cap-brim)"
            stroke="var(--bb-mochi-stroke)"
            strokeWidth={1.4}
          />
        </>
      );
    }
    return (
      <>
        <path d="M14 23 C16 11 48 11 50 23 Z" fill="var(--bb-cap)" stroke="var(--bb-mochi-stroke)" strokeWidth={1.8} />
        <path
          d="M10 22.5 C19 19 45 19 54 23 C51 25.8 43 25.5 32 25.2 C21 25 13 25.5 10 22.5 Z"
          fill="var(--bb-cap-brim)"
          stroke="var(--bb-mochi-stroke)"
          strokeWidth={1.4}
        />
      </>
    );
  }
  if (reverse) {
    return (
      <>
        <path d="M12 25 C14 11 48 11 50 25 Z" fill="var(--bb-cap)" stroke="var(--bb-cap-stroke)" strokeWidth={1.4} />
        <path d="M6 22.5 C10 20 18 20.5 22 24 C17 26.5 9 26.5 6 22.5 Z" fill="var(--bb-cap-brim)" />
      </>
    );
  }
  return (
    <>
      <path d="M12 24.5 C14 10 50 10 52 24.5 Z" fill="var(--bb-cap)" stroke="var(--bb-cap-stroke)" strokeWidth={1.4} />
      <circle cx={32} cy={11.5} r={2.2} fill="var(--bb-cap-button)" />
      <path
        d="M8 23.5 C18 19.5 46 19.5 56 23.8 C53 27 44 26.8 32 26.5 C20 26.3 11 26.5 8 23.5 Z"
        fill="var(--bb-cap-brim)"
      />
    </>
  );
}

export function CoffeeMini() {
  return (
    <g className="bb-coffee" transform="translate(46,43)">
      <rect x={0} y={3.5} width={9.5} height={10.5} rx={2} fill="#ffffff" stroke="#27272a" strokeWidth={1.5} />
      <rect x={-1.2} y={1.5} width={12} height={2.8} rx={1.2} fill="#18181b" />
      <rect x={1.5} y={6.8} width={6.5} height={3.2} rx={0.8} fill="#d97706" opacity={0.55} />
    </g>
  );
}

export function PinstripeCollar({ compact = false }: { compact?: boolean }) {
  if (compact) {
    return <path d="M22 51 H42 L45 56 H19 Z" fill="var(--bb-pinstripe)" stroke="var(--bb-pinstripe-stroke)" strokeWidth={1} />;
  }
  return (
    <>
      <path
        d="M17 55 C20 49 26 48 32 48 C38 48 44 49 47 55 Z"
        fill="var(--bb-pinstripe)"
        stroke="var(--bb-pinstripe-stroke)"
        strokeWidth={1.2}
      />
      <path d="M24 50 V55 M32 49 V55 M40 50 V55" stroke="var(--bb-pinstripe-line)" strokeWidth={1} opacity={0.45} />
    </>
  );
}

export function GoldCollarPin({ color }: { color?: string }) {
  return <circle cx={32} cy={52.5} r={2.2} fill={color ?? "var(--bb-pin-gold)"} />;
}

const MOCHI_SHADES: ShadesGeometry = {
  barX1: 11,
  barX2: 53,
  barY: 30.5,
  barW: 3.2,
  lx: 12.5,
  rx: 34.5,
  y: 28.5,
  w: 17,
  h: 12.5,
  radius: 4.2,
  glint: { lx1: 16.2, ly1: 31.5, lx2: 21, ly2: 37, rx1: 38.2, ry1: 31.5, rx2: 43, ry2: 37, strokeWidth: 2 },
  rimWidth: 0,
};

export function MochiHead(ctx: BabyRenderContext) {
  const { role, state, reaction, color } = ctx;
  const sproutShift = ctx.variant === 1 ? -0.6 : ctx.variant === 2 ? 0.6 : 0;

  return (
    <g className="bb-head">
      <path
        d="M12 35 C12 20 20 14 32 14 C44 14 52 20 52 35 C53.5 47 45.5 53 32 53 C18.5 53 10.5 47 12 35 Z"
        fill="var(--bb-mochi)"
        stroke="var(--bb-mochi-stroke)"
        strokeWidth={2.2}
      />
      {isCapRole(role) ? (
        <CreamCap reverse={role === "qa"} mochi />
      ) : (
        <path
          className="bb-sprout"
          d={`M${27 + sproutShift} 16 C${25 + sproutShift} 7.5 ${34 + sproutShift} 7 ${35 + sproutShift} 13.5 C${38.5 + sproutShift} 9 ${43 + sproutShift} 13 ${39.5 + sproutShift} 17 Z`}
          fill="var(--bb-hair)"
          stroke="var(--bb-mochi-stroke)"
          strokeWidth={1.4}
          strokeLinejoin="round"
        />
      )}
      <ellipse cx={19} cy={42.5} rx={4.4} ry={2.6} fill="var(--bb-blush)" opacity={0.62} />
      <ellipse cx={45} cy={42.5} rx={4.4} ry={2.6} fill="var(--bb-blush)" opacity={0.62} />
      <WayfarerShades {...ctx} geometry={MOCHI_SHADES} />
      <ReactiveMouth state={state} defaultKind={defaultMouthKind(role)} reaction={reaction} cx={32} cy={45.5} />
      {role === "researcher" ? <CoffeeMini /> : null}
      {role === "designer" ? (
        <path
          d="M24 51.5 H40"
          stroke="var(--bb-pinstripe-line)"
          strokeWidth={2.4}
          strokeDasharray="2 2.5"
          strokeLinecap="round"
        />
      ) : null}
      {role === "custom" && color ? <circle cx={32} cy={51.5} r={1.8} fill={color} /> : null}
    </g>
  );
}
