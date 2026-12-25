import { memo, useSyncExternalStore, type CSSProperties } from "react";
import { create } from "zustand";
import { useUi } from "../../../product/state/ui";
import "./botFaces.css";
import "./styles/babyFounder.css";
import "./styles/silhouettes.css";
import "./botFacesReactions.css";
import { resolveBotColor } from "./styles/palette";
import { resolveBotReaction } from "./reactions";
import { normalizeBotSilhouette, renderOrganicSilhouetteFace } from "./styles/silhouettes";
import { useFaceMotion } from "./useFaceMotion";
import { motionPhase } from "./phase";
import { DEFAULT_BOT_FACE_STYLE } from "./styles/meta";
import { renderBabyFounderFace } from "./styles/renderBabyFounder";
import {
  ROLE_META,
  type BotAnimMode,
  type BotFaceProps,
} from "./types";

const REDUCED_MQ = "(prefers-reduced-motion: reduce)";
const subscribeReducedMotion = (cb: () => void) => { const q = typeof window !== "undefined" ? window.matchMedia?.(REDUCED_MQ) : undefined; q?.addEventListener?.("change", cb); return () => q?.removeEventListener?.("change", cb); };
const readReducedMotion = () => typeof window !== "undefined" && window.matchMedia?.(REDUCED_MQ)?.matches === true;

const useBotSunglasses = create<Record<string, boolean>>(() => ({}));
export const syncBotSunglasses = (map: Record<string, boolean>) => useBotSunglasses.setState(map, true);

/** Pure-code Baby-Founder Orbyn Bot Face avatar with soft pastel halo and GPU micro-animations. */
export const BotFace = memo(function BotFace({
  role,
  faceStyle,
  shape,
  sunglasses,
  state = "idle",
  size = 40,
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
  const osReduced = useSyncExternalStore(subscribeReducedMotion, readReducedMotion, () => false);
  const reduceMotion = useUi((ui) => ui.panelAnimationMs === 0) || osReduced;
  const defaultBotFaceStyle = useUi((ui) => ui.botFaceStyle);
  const configuredSunglasses = useBotSunglasses((s) => (phaseSeed && phaseSeed in s ? s[phaseSeed] : s[role]));
  const effectiveSunglasses = sunglasses ?? configuredSunglasses;

  const resolvedStyle = faceStyle ?? defaultBotFaceStyle ?? DEFAULT_BOT_FACE_STYLE;
  const compact = size <= 24;
  const showHalo = halo ?? size >= 24;
  const isAnimated = !reduceMotion && animMode !== "off" && (animated ?? (botAnimations && botAnimMode !== "off"));
  const resolvedAnimMode: BotAnimMode = !isAnimated
    ? "off"
    : animMode ?? (botAnimMode === "expressive" ? "expressive" : "subtle");

  // W7 reactions are canonical (verified, failure, handoff...); legacy names (success, look-up,
  // focus, send, receive) are mapped before the style components see the event.
  const resolvedReaction = resolveBotReaction(reaction);
  const faceReaction = resolvedReaction && reaction ? { ...reaction, kind: resolvedReaction.kind } : undefined;
  const root = useFaceMotion(
    isAnimated && resolvedAnimMode !== "off",
    state,
    reaction,
    true,
  );
  const meta = role === "custom" ? null : ROLE_META[role];
  const resolvedSilhouette = shape ? normalizeBotSilhouette(shape, role) : undefined;
  const resolvedPalette = resolvedSilhouette ? resolveBotColor(color, role) : null;
  const headFill = resolvedPalette
    ? resolvedPalette.bg
    : (color ?? (meta ? meta.colorVar : "var(--color-primary)"));

  const variant = phaseSeed ? Math.round(motionPhase(phaseSeed) * 100) % 4 : 0;
  const rootStyle = {
    "--bf-phase": String(motionPhase(`${role}:${phaseSeed ?? label ?? ""}`)),
    ...(resolvedPalette || color !== undefined || role === "custom"
      ? {
          "--bf-color": headFill,
          "--bf-halo": `color-mix(in srgb, ${headFill} 16%, transparent)`,
        }
      : {}),
  } as CSSProperties;

  return (
    <span
      ref={root}
      className={className ? `bf-root ${className}` : "bf-root"}
      data-role={role}
      data-face-style={resolvedStyle}
      data-shape={resolvedSilhouette}
      data-palette-color={resolvedPalette?.id ?? undefined}
      data-sunglasses={effectiveSunglasses ? "true" : undefined}
      data-state={state}
      data-activity={state === "working" ? activity : undefined}
      data-size={size}
      data-compact={compact ? "true" : undefined}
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
            {resolvedSilhouette
              ? renderOrganicSilhouetteFace({
                  shape: resolvedSilhouette,
                  role,
                  state,
                  color,
                  reaction: faceReaction,
                  sunglasses: effectiveSunglasses,
                })
              : renderBabyFounderFace({
                  style: resolvedStyle,
                  role,
                  state,
                  color,
                  variant,
                  reaction: faceReaction,
                  sunglasses: effectiveSunglasses,
                })}
          </g>
        </svg>
      </span>
      {state === "thinking" ? (
        <span className="bf-think-dots" data-thinking-dots="true" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
      ) : null}
      {state === "failed" ? (
        <span className="bf-fail-dot" data-failed-dot="true" aria-hidden="true" />
      ) : null}
    </span>
  );
});
