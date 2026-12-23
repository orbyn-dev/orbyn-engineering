import type { BotFaceShape } from "../../../../generated/BotFaceShape";
import { resolveBotColor } from "./palette";
import { resolveBotReaction } from "../reactions";
import type { BotReaction, BotRole, BotState } from "../types";

export type BotSilhouetteId =
  | "pill" | "blob" | "pebble" | "squircle" | "cloud" | "shield" | "hex"
  | "gem" | "sprout" | "drop" | "arch" | "clover" | "star" | "block";

export interface BotSilhouetteMeta {
  id: BotSilhouetteId;
  label: string;
  path: string;
}

/** 14 organic geometric silhouettes on a 64x64 viewBox (orbyn-designs#1135, 57734a33). */
export const BOT_SILHOUETTES: readonly BotSilhouetteMeta[] = [
  { id: "pill", label: "Pill", path: "M14 26A18 18 0 0 1 50 26V38A18 18 0 0 1 14 38Z" },
  { id: "blob", label: "Blob", path: "M13 29C12 16 24 9 36 11C49 13 54 23 51 36C48 49 36 55 23 51C13 48 14 39 13 29Z" },
  { id: "pebble", label: "Pebble", path: "M15 24C14 13 27 9 39 12C51 15 55 28 51 41C47 53 31 55 20 49C11 44 16 35 15 24Z" },
  { id: "squircle", label: "Squircle", path: "M32 10C47 10 54 17 54 32S47 54 32 54S10 47 10 32S17 10 32 10Z" },
  { id: "cloud", label: "Cloud", path: "M21 50C5 50 5 27 17 25C17 8 43 7 46 23C61 23 61 50 44 50Z" },
  { id: "shield", label: "Shield", path: "M12 19Q12 11 21 11H43Q52 11 52 19V33Q52 48 32 56Q12 48 12 33Z" },
  { id: "hex", label: "Hex", path: "M32 9L53 20V44L32 55L11 44V20Z" },
  { id: "gem", label: "Gem", path: "M32 8Q36 8 40 12L52 24Q58 32 52 40L40 52Q32 58 24 52L12 40Q6 32 12 24L24 12Q28 8 32 8Z" },
  { id: "sprout", label: "Sprout", path: "M32 53C17 53 11 43 13 30C15 19 25 14 32 18C39 10 51 15 51 28C51 43 46 53 32 53Z" },
  { id: "drop", label: "Drop", path: "M32 8C42 21 52 30 52 40A20 20 0 1 1 12 40C12 30 22 21 32 8Z" },
  { id: "arch", label: "Arch", path: "M14 52V28A18 18 0 0 1 50 28V52Q32 56 14 52Z" },
  { id: "clover", label: "Clover", path: "M32 12C40 6 52 16 46 26C56 30 54 46 42 46C38 56 26 56 22 46C10 46 8 30 18 26C12 16 24 6 32 12Z" },
  { id: "star", label: "Star", path: "M32 8L38 18L50 16L46 28L56 36L45 43L46 54L32 50L18 54L19 43L8 36L18 28L14 16L26 18Z" },
  { id: "block", label: "Block", path: "M20 11H28L30 14H34L36 11H44L53 20V44L44 53H20L11 44V20Z" },
];

export const BOT_SILHOUETTE_IDS: readonly BotSilhouetteId[] = BOT_SILHOUETTES.map((item) => item.id);

const SILHOUETTE_BY_ID = Object.fromEntries(
  BOT_SILHOUETTES.map((item) => [item.id, item]),
) as Readonly<Record<BotSilhouetteId, BotSilhouetteMeta>>;

export const VALID_BOT_FACE_SHAPES: ReadonlySet<BotFaceShape> = new Set<BotFaceShape>([
  "circle", "squircle", "hex", "pill", "diamond", "arch",
  "blob", "pebble", "cloud", "shield", "gem", "sprout", "drop", "clover", "star", "block",
]);

export function isBotFaceShape(value: unknown): value is BotFaceShape {
  return typeof value === "string" && VALID_BOT_FACE_SHAPES.has(value as BotFaceShape);
}

export const DEFAULT_ROLE_SILHOUETTE_ID: Readonly<Record<BotRole, BotSilhouetteId>> = {
  chief_of_staff: "gem",
  builder: "block",
  designer: "squircle",
  reviewer: "shield",
  qa: "hex",
  researcher: "cloud",
  custom: "clover",
};

/** Maps any wire BotFaceShape (including legacy circle/diamond) to one of the 14 silhouettes. */
export function normalizeBotSilhouette(shape?: BotFaceShape | string | null, role: BotRole = "custom"): BotSilhouetteId {
  if (shape) {
    if (shape in SILHOUETTE_BY_ID) return shape as BotSilhouetteId;
    if (shape === "diamond") return "gem";
    if (shape === "circle") return "cloud";
  }
  return DEFAULT_ROLE_SILHOUETTE_ID[role];
}

export function silhouetteMetaOf(shape?: BotFaceShape | string | null, role: BotRole = "custom"): BotSilhouetteMeta {
  return SILHOUETTE_BY_ID[normalizeBotSilhouette(shape, role)];
}

export interface RenderOrganicSilhouetteInput {
  shape: BotFaceShape;
  role: BotRole;
  state: BotState;
  color?: string;
  reaction?: BotReaction;
  sunglasses?: boolean;
}

/** Renders one of the 14 organic silhouettes with AA-selected eye ink and expressive micro-animations. */
export function renderOrganicSilhouetteFace({
  shape, role, state, color, reaction, sunglasses,
}: RenderOrganicSilhouetteInput) {
  const meta = silhouetteMetaOf(shape, role);
  const resolved = resolveBotColor(color, role);
  const isFailed = state === "failed";
  const isWaiting = state === "waiting";
  const isThinking = state === "thinking";
  const isVerified = !isFailed && resolveBotReaction(reaction)?.kind === "verified";
  const cy = meta.id === "drop" ? 37 : meta.id === "cloud" ? 34 : 31;
  const topY = cy - 5.25;

  return (
    <g className="bb-head bf-silhouette-head" data-silhouette={meta.id}>
      <path
        className="bf-silhouette-body"
        d={meta.path}
        fill={resolved.bg}
        stroke="color-mix(in srgb, var(--color-text) 16%, transparent)"
        strokeWidth={1}
      />
      {sunglasses ? (
        <g className="bf-eyes bb-shades" data-eye-style="shades" data-eye-expression={isFailed ? "concerned" : isWaiting ? "attentive" : "normal"}>
          <path d={`M14 ${topY + 3.5}H50`} stroke="#111111" strokeWidth={2.6} strokeLinecap="round" />
          <rect x={16} y={topY} width={13.5} height={9.5} rx={3.2} fill="#111111" stroke="#FFFFFF" strokeWidth={1.3} />
          <rect x={34.5} y={topY} width={13.5} height={9.5} rx={3.2} fill="#111111" stroke="#FFFFFF" strokeWidth={1.3} />
          {isFailed ? (
            <g data-eye-mark="concerned" fill="none" stroke={resolved.ink} strokeWidth={1.8} strokeLinecap="round">
              <path d={`M17.5 ${topY - 2}L27 ${topY - 3.8}`} />
              <path d={`M37 ${topY - 3.8}L46.5 ${topY - 2}`} />
            </g>
          ) : null}
          <g className="bb-eyes-open">
            <path className="bb-glint" d={`M19 ${topY + 2.2}L22.5 ${topY + 6.8}`} stroke="#FFFFFF" strokeWidth={1.6} strokeLinecap="round" opacity={isFailed ? 0.35 : 0.78} />
            <path className="bb-glint" d={`M37.5 ${topY + 2.2}L41 ${topY + 6.8}`} stroke="#FFFFFF" strokeWidth={1.6} strokeLinecap="round" opacity={isFailed ? 0.35 : 0.78} />
          </g>
          {isVerified ? (
            <g className="bb-eyes-happy" data-eye-mark="happy" fill="none" stroke="#4ade80" strokeWidth={2.1} strokeLinecap="round">
              <path d={`M19.5 ${cy + 1}Q22.75 ${cy - 3.2} 26 ${cy + 1}`} />
              <path d={`M38 ${cy + 1}Q41.25 ${cy - 3.2} 44.5 ${cy + 1}`} />
            </g>
          ) : null}
        </g>
      ) : isThinking ? (
        <g className="bf-eyes bb-eyes bf-sil-thinking" data-eye-style="open" data-eye-expression="thinking" data-silhouette-thinking="true" fill={resolved.ink}>
          <circle className="bf-sil-dot bf-sil-dot-1" cx={23} cy={cy} r={2.8} />
          <circle className="bf-sil-dot bf-sil-dot-2" cx={32} cy={cy} r={2.8} />
          <circle className="bf-sil-dot bf-sil-dot-3" cx={41} cy={cy} r={2.8} />
        </g>
      ) : (
        <g className="bf-eyes bb-eyes" data-eye-style="open" data-eye-expression={isFailed ? "concerned" : isWaiting ? "attentive" : "normal"}>
          <g className="bb-eyes-open">
            <g className="bf-eye-l bb-eye">
              <rect
                x={isWaiting ? 21.3 : 22}
                y={isWaiting ? topY - 0.8 : isFailed ? topY + 0.6 : topY}
                width={isWaiting ? 6.4 : 5.5}
                height={isWaiting ? 12 : isFailed ? 9.2 : 10.5}
                rx={isWaiting ? 3.2 : 2.75}
                fill={resolved.ink}
              />
            </g>
            <g className="bf-eye-r bb-eye">
              <rect
                x={isWaiting ? 36.3 : 36.5}
                y={isWaiting ? topY - 0.8 : isFailed ? topY + 0.6 : topY}
                width={isWaiting ? 6.4 : 5.5}
                height={isWaiting ? 12 : isFailed ? 9.2 : 10.5}
                rx={isWaiting ? 3.2 : 2.75}
                fill={resolved.ink}
              />
            </g>
            {isFailed ? (
              <g data-eye-mark="concerned" fill="none" stroke={resolved.ink} strokeWidth={1.9} strokeLinecap="round">
                <path d={`M19.5 ${topY - 1.2}L28.5 ${topY - 3.2}`} />
                <path d={`M35.5 ${topY - 3.2}L44.5 ${topY - 1.2}`} />
              </g>
            ) : null}
          </g>
          {isVerified ? (
            <g className="bb-eyes-happy" data-eye-mark="happy" fill="none" stroke={resolved.ink} strokeWidth={2.8} strokeLinecap="round" strokeLinejoin="round">
              <path className="bf-eye-l" d={`M20 ${cy + 2}L25 ${cy - 3.5}L30 ${cy + 2}`} />
              <path className="bf-eye-r" d={`M34 ${cy + 2}L39 ${cy - 3.5}L44 ${cy + 2}`} />
            </g>
          ) : null}
        </g>
      )}
      {isVerified && state === "idle" ? (
        <g className="bf-smile" aria-hidden="true">
          <path d={`M26 ${cy + 10.5}Q32 ${cy + 15.5} 38 ${cy + 10.5}`} fill="none" stroke={resolved.ink} strokeWidth={2.4} strokeLinecap="round" />
        </g>
      ) : null}
    </g>
  );
}
