import {
  CoffeeMini,
  CreamCap,
  ExpressiveEyes,
  GoldCollarPin,
  MochiHead,
  PinstripeCollar,
  ReactiveMouth,
  WayfarerShades,
  defaultMouthKind,
  isCapRole,
  type BabyRenderContext,
  type OpenEyesGeometry,
  type ShadesGeometry,
} from "./accessories";

const BABY_BOSS_EYES: OpenEyesGeometry = {
  lx: 22,
  rx: 42,
  cy: 33,
  rxRadius: 3.6,
  ryRadius: 4.6,
  glintR: 1.45,
};

const PEEK_A_BOO_EYES: OpenEyesGeometry = {
  lx: 22.5,
  rx: 41.5,
  cy: 27.6,
  rxRadius: 3.9,
  ryRadius: 4.0,
  glintR: 1.5,
};

const CAP_BABY_EYES: OpenEyesGeometry = {
  lx: 22,
  rx: 42,
  cy: 34.5,
  rxRadius: 3.6,
  ryRadius: 4.5,
  glintR: 1.45,
};

const BABY_BOSS_SHADES: ShadesGeometry = {
  barX1: 10.5,
  barX2: 53.5,
  barY: 29.5,
  barW: 3.2,
  lx: 11.5,
  rx: 34.5,
  y: 27.5,
  w: 18,
  h: 13.5,
  radius: 4.5,
  rivets: { lx: 14.2, rx: 49.8, y: 30.2 },
  glint: { lx1: 16, ly1: 30.8, lx2: 21.5, ly2: 37, rx1: 39, ry1: 30.8, rx2: 44.5, ry2: 37, strokeWidth: 2 },
  rimWidth: 1.2,
};

const CAP_BABY_SHADES: ShadesGeometry = {
  barX1: 12,
  barX2: 52,
  barY: 31.5,
  barW: 2.8,
  lx: 13,
  rx: 34.5,
  y: 30,
  w: 16.5,
  h: 11.5,
  radius: 4,
  glint: { lx1: 16.5, ly1: 32.5, lx2: 21, ly2: 38, rx1: 38, ry1: 32.5, rx2: 42.5, ry2: 38, strokeWidth: 1.8 },
  rimWidth: 0,
};

export function renderMochiStyle(ctx: BabyRenderContext) {
  return <MochiHead {...ctx} />;
}

export function renderBabyBossStyle(ctx: BabyRenderContext) {
  const { role, state, reaction, color, variant } = ctx;
  const sproutShift = variant === 1 ? -0.6 : variant === 2 ? 0.6 : 0;

  return (
    <g className="bb-head">
      <circle cx={32} cy={33} r={26} fill="var(--bb-bg-disc)" />
      {role === "designer" ? (
        <PinstripeCollar />
      ) : (
        <path d="M18 55 C21 50 26 48.5 32 48.5 C38 48.5 43 50 46 55 Z" fill="var(--bb-hoodie)" />
      )}
      <circle cx={13.5} cy={34} r={4.8} fill="var(--bb-skin-warm)" />
      <circle cx={50.5} cy={34} r={4.8} fill="var(--bb-skin-warm)" />
      <path
        d="M14 31 C14 19 21 15 32 15 C43 15 50 19 50 31 C51.5 42.5 44.5 51 32 51 C19.5 51 12.5 42.5 14 31 Z"
        fill="var(--bb-skin)"
      />
      <ellipse cx={19.8} cy={40.5} rx={4.2} ry={2.6} fill="var(--bb-blush)" opacity={0.52} />
      <ellipse cx={44.2} cy={40.5} rx={4.2} ry={2.6} fill="var(--bb-blush)" opacity={0.52} />
      {isCapRole(role) ? (
        <CreamCap reverse={role === "qa"} />
      ) : (
        <>
          <path
            className="bb-sprout"
            d={`M${26 + sproutShift} 16 C${23 + sproutShift} 8 ${33 + sproutShift} 7 ${35 + sproutShift} 13 C${38 + sproutShift} 8 ${44 + sproutShift} 12 ${40 + sproutShift} 17 Z`}
            fill="var(--bb-hair)"
          />
          <path
            d="M16 25 C17 15 25 11.5 34 12.5 C43 13.5 48 18 48 25 C43 20.5 36 19 28 20 C22 20.8 18.5 22.5 16 25 Z"
            fill="var(--bb-hair)"
          />
        </>
      )}
      {ctx.sunglasses === false ? (
        <ExpressiveEyes {...ctx} geometry={BABY_BOSS_EYES} />
      ) : (
        <WayfarerShades {...ctx} geometry={BABY_BOSS_SHADES} />
      )}
      <ReactiveMouth state={state} defaultKind={defaultMouthKind(role)} reaction={reaction} cx={32} cy={44.8} />
      {role === "researcher" ? <CoffeeMini /> : null}
      {role === "chief_of_staff" ? <GoldCollarPin /> : null}
      {role === "custom" && color ? <GoldCollarPin color={color} /> : null}
    </g>
  );
}

export function renderPeekABooStyle(ctx: BabyRenderContext) {
  const { role, state, reaction, variant } = ctx;
  const sproutShift = variant === 1 ? -0.6 : variant === 2 ? 0.6 : 0;

  return (
    <g className="bb-head">
      <circle cx={32} cy={33} r={26} fill="var(--bb-bg-disc)" />
      <circle cx={13.5} cy={35} r={4.6} fill="var(--bb-skin-warm)" />
      <circle cx={50.5} cy={35} r={4.6} fill="var(--bb-skin-warm)" />
      <path
        d="M14 31 C14 19 21 14.5 32 14.5 C43 14.5 50 19 50 31 C51.5 43 44.5 51.5 32 51.5 C19.5 51.5 12.5 43 14 31 Z"
        fill="var(--bb-skin)"
      />
      {isCapRole(role) ? (
        <CreamCap reverse={role === "qa"} />
      ) : (
        <>
          <path
            className="bb-sprout"
            d={`M${28 + sproutShift} 14 C${26 + sproutShift} 7 ${35 + sproutShift} 6.5 ${37 + sproutShift} 12.5 C${40 + sproutShift} 9 ${44 + sproutShift} 12.5 ${41 + sproutShift} 16 Z`}
            fill="var(--bb-hair)"
          />
          <path
            d="M16 21 C17 13 25 10.5 33 11 C42 11.5 48 15.5 48 21 C42 17 35 16 26 17.2 C21 18 18 19.5 16 21 Z"
            fill="var(--bb-hair)"
          />
        </>
      )}
      <ExpressiveEyes {...ctx} geometry={PEEK_A_BOO_EYES} />
      <ellipse cx={18.8} cy={41.2} rx={4.4} ry={2.7} fill="var(--bb-blush)" opacity={0.58} />
      <ellipse cx={45.2} cy={41.2} rx={4.4} ry={2.7} fill="var(--bb-blush)" opacity={0.58} />
      <g data-low-shades="true" aria-hidden="true">
        <path d="M12 35.6 H52" stroke="var(--bb-shades)" strokeWidth={2.4} strokeLinecap="round" />
        <rect x={13.5} y={34.4} width={15.5} height={7.2} rx={3.2} fill="var(--bb-shades)" stroke="var(--bb-shades-rim)" strokeWidth={1} />
        <rect x={35} y={34.4} width={15.5} height={7.2} rx={3.2} fill="var(--bb-shades)" stroke="var(--bb-shades-rim)" strokeWidth={1} />
      </g>
      <ReactiveMouth
        state={state}
        defaultKind={role === "chief_of_staff" ? "open" : defaultMouthKind(role)}
        reaction={reaction}
        cx={32}
        cy={45.2}
      />
      {role === "researcher" ? <CoffeeMini /> : null}
      {role === "designer" ? <PinstripeCollar compact /> : null}
    </g>
  );
}

export function renderCapBabyStyle(ctx: BabyRenderContext) {
  const { role, state, reaction } = ctx;
  const reverse = role === "qa";

  return (
    <g className="bb-head">
      <circle cx={32} cy={34} r={25} fill="var(--bb-bg-disc)" />
      <circle cx={14} cy={36} r={4.6} fill="var(--bb-skin-warm)" />
      <circle cx={50} cy={36} r={4.6} fill="var(--bb-skin-warm)" />
      <path
        d="M15 32 C15 21 22 18 32 18 C42 18 49 21 49 32 C50.5 43.5 44 51.5 32 51.5 C20 51.5 13.5 43.5 15 32 Z"
        fill="var(--bb-skin)"
      />
      <ellipse cx={19.5} cy={42} rx={4.5} ry={2.7} fill="var(--bb-blush)" opacity={0.58} />
      <ellipse cx={44.5} cy={42} rx={4.5} ry={2.7} fill="var(--bb-blush)" opacity={0.58} />
      <path d="M10 27.5 C12 9 52 9 54 27.5 Z" fill="var(--bb-cap)" stroke="var(--bb-cap-stroke)" strokeWidth={1.5} />
      <circle cx={32} cy={10.5} r={2.6} fill="var(--bb-cap-button)" />
      <path d="M32 11 V24" stroke="var(--bb-cap-button)" strokeWidth={1.4} />
      {reverse ? (
        <path d="M5 24.5 C9 21.5 19 22 24 26.5 C18 29.5 8 29.5 5 24.5 Z" fill="var(--bb-cap-brim)" />
      ) : (
        <path
          d="M6 26.5 C17 21 47 21 58 27 C55 31 44 29.5 32 29.2 C20 29 9 30.5 6 26.5 Z"
          fill="var(--bb-cap-brim)"
        />
      )}
      {ctx.sunglasses ? (
        <WayfarerShades {...ctx} geometry={CAP_BABY_SHADES} />
      ) : (
        <ExpressiveEyes {...ctx} geometry={CAP_BABY_EYES} />
      )}
      <ReactiveMouth state={state} defaultKind={defaultMouthKind(role, "tongue")} reaction={reaction} cx={32} cy={45.2} />
      {role === "researcher" ? <CoffeeMini /> : null}
      {role === "designer" ? <PinstripeCollar compact /> : null}
    </g>
  );
}
