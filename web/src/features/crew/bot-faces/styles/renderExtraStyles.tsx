import {
  CoffeeMini,
  ReactiveMouth,
  WayfarerShades,
  defaultMouthKind,
  glintColorFor,
  type BabyRenderContext,
  type ShadesGeometry,
} from "./accessories";
import { resolveBotReaction } from "../reactions";

const COFFEE_HOODIE_SHADES: ShadesGeometry = {
  barX1: 15,
  barX2: 49,
  barY: 30.5,
  barW: 2.6,
  lx: 16,
  rx: 34,
  y: 29,
  w: 14,
  h: 10,
  radius: 3.5,
  glint: { lx1: 19, ly1: 31.4, lx2: 22.5, ly2: 36, rx1: 37, ry1: 31.4, rx2: 40.5, ry2: 36, strokeWidth: 1.6 },
  rimWidth: 0,
};

const DOODLE_SHADES: ShadesGeometry = {
  barX1: 11.5,
  barX2: 52.5,
  barY: 29.5,
  barW: 2.8,
  lx: 13,
  rx: 34.5,
  y: 28,
  w: 16.5,
  h: 11.5,
  radius: 3.8,
  glint: { lx1: 16.5, ly1: 30.8, lx2: 20.5, ly2: 36, rx1: 38, ry1: 30.8, rx2: 42, ry2: 36, strokeWidth: 1.8 },
  frameFill: "var(--bb-ink)",
  rimStroke: "var(--bb-ink)",
  rimWidth: 0,
  defaultGlint: "var(--bb-paper)",
};

const AHOGE_SHADES: ShadesGeometry = {
  barX1: 11.5,
  barX2: 52.5,
  barY: 30,
  barW: 3,
  lx: 13,
  rx: 34,
  y: 28.2,
  w: 17,
  h: 12.2,
  radius: 4.2,
  glint: { lx1: 17, ly1: 31, lx2: 21.5, ly2: 36.5, rx1: 40, ry1: 31, rx2: 44.5, ry2: 36.5, strokeWidth: 1.9 },
  rimWidth: 0,
};

export function renderCoffeeHoodieStyle(ctx: BabyRenderContext) {
  const { role, state, reaction } = ctx;

  return (
    <g className="bb-head">
      <path
        d="M10 36 C10 15 19 9 32 9 C45 9 54 15 54 36 C54 49 48 56 32 56 C16 56 10 49 10 36 Z"
        fill="var(--bb-hoodie)"
        stroke="var(--bb-hoodie-dark)"
        strokeWidth={1.8}
      />
      <line x1={25} y1={48} x2={25} y2={56} stroke="var(--bb-hoodie-cord)" strokeWidth={2.2} strokeLinecap="round" />
      <line x1={39} y1={48} x2={39} y2={56} stroke="var(--bb-hoodie-cord)" strokeWidth={2.2} strokeLinecap="round" />
      <circle cx={32} cy={33} r={16.5} fill="var(--bb-skin)" />
      <path
        d="M17 28 C19 18 26 16 34 16.5 C41 17 46 21 47 28 C42 23.5 36 22 29 22.8 C23 23.5 19.5 25 17 28 Z"
        fill="var(--bb-hair)"
      />
      <ellipse cx={21} cy={39.5} rx={3.8} ry={2.3} fill="var(--bb-blush)" opacity={0.6} />
      <ellipse cx={43} cy={39.5} rx={3.8} ry={2.3} fill="var(--bb-blush)" opacity={0.6} />
      <WayfarerShades {...ctx} geometry={COFFEE_HOODIE_SHADES} />
      <ReactiveMouth state={state} defaultKind={defaultMouthKind(role, "grin")} reaction={reaction} cx={32} cy={43.2} />
      <CoffeeMini />
      <path
        d="M49 41 Q50.5 39 49 37 M52.5 41 Q54 39 52.5 37"
        fill="none"
        stroke="var(--bb-ink)"
        strokeWidth={1.2}
        strokeLinecap="round"
        opacity={0.5}
      />
    </g>
  );
}

export function renderDoodleStyle(ctx: BabyRenderContext) {
  const { role, state, reaction, variant } = ctx;
  const sproutShift = variant === 1 ? -0.6 : variant === 2 ? 0.6 : 0;

  return (
    <g className="bb-head">
      <circle cx={32} cy={33} r={25} fill="var(--bb-bg-disc)" />
      <path
        d="M14 33 C13.5 20 21 14 32 14.5 C43.5 14 50.5 20 50 33 C51.5 44.5 44 51.5 32 51 C20 51.5 12.5 44.5 14 33 Z"
        fill="var(--bb-paper)"
        stroke="var(--bb-ink)"
        strokeWidth={2.4}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        className="bb-sprout"
        d={`M${29 + sproutShift} 14.5 C${26 + sproutShift} 7 ${35 + sproutShift} 6 ${35 + sproutShift} 12.5 C${39 + sproutShift} 8 ${45 + sproutShift} 12 ${40 + sproutShift} 16`}
        fill="none"
        stroke="var(--bb-ink)"
        strokeWidth={2.4}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M16.5 41.5 L19 39.5 M19.5 42 L22 40 M42 41.5 L44.5 39.5 M45 42 L47.5 40"
        stroke="var(--bb-blush)"
        strokeWidth={2}
        strokeLinecap="round"
      />
      <WayfarerShades {...ctx} geometry={DOODLE_SHADES} />
      <ReactiveMouth
        state={state}
        defaultKind={defaultMouthKind(role, "tongue")}
        reaction={reaction}
        cx={32}
        cy={44.2}
        strokeColor="var(--bb-ink)"
      />
      {role === "researcher" ? <CoffeeMini /> : null}
    </g>
  );
}

export function renderPixelStyle(ctx: BabyRenderContext) {
  const { role, state, color, variant, reaction } = ctx;
  const isFailed = state === "failed";
  const isSuccess = !isFailed && resolveBotReaction(reaction)?.kind === "verified";
  const glintColor = glintColorFor(role, color);
  const glintOffset = variant === 1 ? -1 : variant === 2 ? 1 : 0;
  const sproutX = variant === 1 ? 24 : 28;

  return (
    <g className="bb-head" shapeRendering="crispEdges">
      <rect x={6} y={6} width={52} height={52} rx={14} fill="var(--bb-bg-disc)" />
      <rect className="bb-sprout" x={sproutX} y={8} width={4} height={4} fill="var(--bb-pixel-hair)" />
      <rect className="bb-sprout" x={sproutX + 4} y={12} width={4} height={4} fill="var(--bb-pixel-hair)" />
      <rect x={20} y={16} width={24} height={4} fill="var(--bb-pixel-hair)" />
      <rect x={16} y={20} width={32} height={4} fill="var(--bb-pixel-hair)" />
      <rect x={16} y={24} width={32} height={20} fill="var(--bb-skin)" />
      <rect x={12} y={32} width={40} height={12} fill="var(--bb-skin)" />
      <rect x={20} y={44} width={24} height={4} fill="var(--bb-skin)" />
      <rect x={16} y={36} width={4} height={4} fill="var(--bb-blush)" />
      <rect x={44} y={36} width={4} height={4} fill="var(--bb-blush)" />
      <g className="bf-eyes bb-shades">
        <g
          data-shades-failed={isFailed ? "true" : undefined}
          transform={isFailed ? "rotate(6 32 33) translate(0 1.4)" : undefined}
        >
          <rect x={12} y={28} width={40} height={4} fill="#09090b" />
          <rect x={16} y={28} width={12} height={8} fill="#09090b" />
          <rect x={36} y={28} width={12} height={8} fill="#09090b" />
          {isFailed ? (
            <>
              <path
                data-lens-mark="error"
                d="M19 30 L25 34 M25 30 L19 34 M39 30 L45 34 M45 30 L39 34"
                stroke="#f87171"
                strokeWidth={2}
                strokeLinecap="square"
              />
            </>
          ) : isSuccess ? (
            <>
              <path
                data-lens-mark="success"
                d="M18 32 L21 34.5 L26 29.5 M38 32 L41 34.5 L46 29.5"
                fill="none"
                stroke="#4ade80"
                strokeWidth={2}
                strokeLinecap="square"
              />
            </>
          ) : (
            <>
              <rect className="bb-glint" x={20 + glintOffset} y={28} width={4} height={4} fill={glintColor} opacity={0.9} />
              <rect className="bb-glint" x={40 + glintOffset} y={28} width={4} height={4} fill={glintColor} opacity={0.9} />
            </>
          )}
        </g>
      </g>
      {isFailed ? (
        <rect x={28} y={42} width={8} height={2} fill="var(--bb-mouth)" />
      ) : state === "thinking" ? (
        <rect x={30} y={40} width={4} height={4} fill="var(--bb-mouth)" />
      ) : (
        <>
          <rect x={28} y={40} width={8} height={4} fill="var(--bb-mouth)" />
          <rect x={30} y={42} width={4} height={2} fill="var(--bb-tongue-soft)" />
        </>
      )}
      <rect x={20} y={48} width={24} height={4} fill="var(--bb-hoodie)" />
      {role === "researcher" ? <CoffeeMini /> : null}
    </g>
  );
}

export function renderAhogeStyle(ctx: BabyRenderContext) {
  const { role, state, reaction, variant } = ctx;
  const sproutShift = variant === 1 ? -0.6 : variant === 2 ? 0.6 : 0;

  return (
    <g className="bb-head">
      <circle cx={32} cy={34} r={25} fill="var(--bb-bg-disc)" />
      <path
        className="bb-sprout"
        d={`M${31 + sproutShift} 18 C${27 + sproutShift} 6 ${39 + sproutShift} 4 ${41 + sproutShift} 11 C${36 + sproutShift} 9.5 ${33 + sproutShift} 13 ${34 + sproutShift} 18 Z`}
        fill="var(--bb-hair)"
      />
      <circle cx={14} cy={35} r={4.5} fill="var(--bb-skin-warm)" />
      <circle cx={50} cy={35} r={4.5} fill="var(--bb-skin-warm)" />
      <path
        d="M14.5 32 C14.5 20 21.5 16 32 16 C42.5 16 49.5 20 49.5 32 C51 43 44 51.5 32 51.5 C20 51.5 13 43 14.5 32 Z"
        fill="var(--bb-skin)"
      />
      <path
        d="M16 26 C17.5 17 25 14 34 14.8 C42.5 15.5 47.5 19.5 48 26 C42.5 22 36 20.5 28 21.5 C22 22.2 18.5 23.8 16 26 Z"
        fill="var(--bb-hair)"
      />
      <ellipse cx={19.5} cy={41.5} rx={4.4} ry={2.7} fill="var(--bb-blush)" opacity={0.62} />
      <ellipse cx={44.5} cy={41.5} rx={4.4} ry={2.7} fill="var(--bb-blush)" opacity={0.62} />
      <WayfarerShades {...ctx} geometry={AHOGE_SHADES} />
      <ReactiveMouth state={state} defaultKind={defaultMouthKind(role, "open")} reaction={reaction} cx={32} cy={44.5} />
      {role === "researcher" ? <CoffeeMini /> : null}
    </g>
  );
}
