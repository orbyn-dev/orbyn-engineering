import type { BotFaceStyle, BotReaction, BotRole, BotState } from "../types";
import type { BabyRenderContext } from "./accessories";
import {
  renderBabyBossStyle,
  renderCapBabyStyle,
  renderMochiStyle,
  renderPeekABooStyle,
} from "./renderCoreStyles";
import {
  renderAhogeStyle,
  renderCoffeeHoodieStyle,
  renderDoodleStyle,
  renderPixelStyle,
} from "./renderExtraStyles";
import { resolveBotReaction } from "../reactions";

export interface RenderBabyFounderInput {
  style: BotFaceStyle;
  role: BotRole;
  state: BotState;
  color?: string;
  variant: number;
  reaction?: BotReaction;
  sunglasses?: boolean;
}

/** Dispatches to the selected pure-code Baby-Founder SVG style and preserves `.bf-smile` on idle success. */
export function renderBabyFounderFace({
  style,
  role,
  state,
  color,
  variant,
  reaction,
  sunglasses,
}: RenderBabyFounderInput) {
  const ctx: BabyRenderContext = { role, state, color, variant, reaction, sunglasses };

  let content;
  switch (style) {
    case "baby_boss":
      content = renderBabyBossStyle(ctx);
      break;
    case "peek_a_boo":
      content = renderPeekABooStyle(ctx);
      break;
    case "cap_baby":
      content = renderCapBabyStyle(ctx);
      break;
    case "coffee_hoodie":
      content = renderCoffeeHoodieStyle(ctx);
      break;
    case "doodle":
      content = renderDoodleStyle(ctx);
      break;
    case "pixel":
      content = renderPixelStyle(ctx);
      break;
    case "ahoge":
      content = renderAhogeStyle(ctx);
      break;
    case "mochi":
    default:
      content = renderMochiStyle(ctx);
      break;
  }

  return (
    <>
      {content}
      {resolveBotReaction(reaction)?.kind === "verified" && state === "idle" ? (
        <g className="bf-smile" aria-hidden="true">
          <path d="M26.5 44.5 Q32 49.5 37.5 44.5" fill="none" stroke="#4ade80" strokeWidth={1.6} strokeLinecap="round" />
        </g>
      ) : null}
    </>
  );
}
