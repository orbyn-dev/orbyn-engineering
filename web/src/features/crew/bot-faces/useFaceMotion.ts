import { useEffect, useRef, useState } from "react";
import { consumeBotReaction, reactionFitsState, resolveBotReaction } from "./reactions";
import type { BotReaction, BotState } from "./types";

let visibility: IntersectionObserver | undefined;
const visibleFaces = new Set<HTMLElement>();
/** Animated reactions holding a timer, so an offscreen face or hidden pane can stop them. */
const activeStops = new WeakMap<HTMLElement, () => void>();
function syncWindowVisibility() {
  for (const node of visibleFaces) node.toggleAttribute("data-background", document.visibilityState === "hidden");
}
function stopAnimated(node: HTMLElement) {
  activeStops.get(node)?.();
}

/** One observer per window, including long transcript and sidebar lists. */
export function useFaceMotion(
  enabled: boolean,
  state: BotState,
  reaction?: BotReaction,
  staticWhenStill = false,
) {
  const root = useRef<HTMLSpanElement>(null);
  const resolved = resolveBotReaction(reaction);
  const key = resolved?.key;
  const kind = resolved?.kind;
  const side = resolved?.side;
  const direction = resolved?.direction;
  const durationMs = resolved?.durationMs;
  // State changes that keep the reaction compatible (for example a handoff recipient starting
  // work) must not interrupt the in-flight gesture; only a state that stops fitting ends it.
  const stateFits = kind !== undefined && reactionFitsState(kind, state);

  useEffect(() => {
    const node = root.current;
    if (!node || !enabled) return;
    if (!visibleFaces.size) document.addEventListener("visibilitychange", syncWindowVisibility);
    visibleFaces.add(node);
    node.toggleAttribute("data-background", document.visibilityState === "hidden");
    if (typeof IntersectionObserver !== "undefined") {
      visibility ??= new IntersectionObserver((entries) => {
        for (const entry of entries) {
          const target = entry.target as HTMLElement;
          target.toggleAttribute("data-offscreen", !entry.isIntersecting);
          // Leaving the viewport stops the event: no timer keeps running offscreen.
          if (!entry.isIntersecting) stopAnimated(target);
        }
      });
      visibility.observe(node);
    }
    return () => {
      visibleFaces.delete(node);
      if (!visibleFaces.size) document.removeEventListener("visibilitychange", syncWindowVisibility);
      node.removeAttribute("data-background");
      visibility?.unobserve(node);
      node.removeAttribute("data-offscreen");
    };
  }, [enabled]);

  useEffect(() => {
    const node = root.current;
    if (!node || !kind || !key || durationMs === undefined) return;
    // Consume before every guard: a hidden, offscreen, tiny, reduced-motion, Off or wrong-state
    // event never replays when the face later becomes visible, larger or animated.
    if (!consumeBotReaction(key)) return;
    const clear = () => {
      delete node.dataset.reaction;
      delete node.dataset.reactionStatic;
      delete node.dataset.reactionSide;
      delete node.dataset.reactionDirection;
    };
    if (document.visibilityState === "hidden" || node.hasAttribute("data-offscreen")) return;
    if (!stateFits) return;
    if (side) node.dataset.reactionSide = side;
    else delete node.dataset.reactionSide;
    if (direction) node.dataset.reactionDirection = direction;
    else delete node.dataset.reactionDirection;
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
    if (enabled && !reduced) {
      delete node.dataset.reactionStatic;
      node.dataset.reaction = kind;
      let timer: number | null = null;
      const stop = () => {
        if (timer !== null) {
          window.clearTimeout(timer);
          timer = null;
        }
        if (activeStops.get(node) === stop) activeStops.delete(node);
        delete node.dataset.reaction;
        delete node.dataset.reactionSide;
        delete node.dataset.reactionDirection;
      };
      const onVisibility = () => {
        if (document.visibilityState === "hidden") stop();
      };
      activeStops.set(node, stop);
      timer = window.setTimeout(stop, durationMs);
      document.addEventListener("visibilitychange", onVisibility);
      return () => {
        document.removeEventListener("visibilitychange", onVisibility);
        stop();
      };
    }
    // Off, reduced motion and deliberately still rows keep the static alternative and never
    // animate. It lasts while the parent holds the event; no timer runs.
    if (staticWhenStill) {
      delete node.dataset.reaction;
      node.dataset.reactionStatic = kind;
      return clear;
    }
  }, [enabled, stateFits, key, kind, side, direction, durationMs, staticWhenStill]);

  return root;
}

/**
 * Derives one-shot reactions from live durable state transitions (never on initial mount/hydration).
 * Celebrates "verified" only on explicit completion evidence (e.g. `lastRunState === "completed"`),
 * never on config-load `thinking -> idle`, cancellation, or failed sends.
 */
export function useBotStateReaction(
  seedId: string,
  state: BotState,
  options?: { lastRunState?: string | null; activeRunId?: string | null; verified?: boolean },
): BotReaction | undefined {
  const lastRunState = options?.lastRunState ?? null;
  const activeRunId = options?.activeRunId ?? null;
  const verified = options?.verified === true;
  const prevRef = useRef<{ seedId: string; state: BotState; runId: string | null } | null>(null);
  const seqRef = useRef(0);
  const [reaction, setReaction] = useState<BotReaction | undefined>(undefined);

  useEffect(() => {
    const prev = prevRef.current;
    prevRef.current = { seedId, state, runId: activeRunId };
    if (!prev || prev.seedId !== seedId) {
      setReaction(undefined);
      return;
    }
    if (prev.state === state && prev.runId === activeRunId) return;

    const wasLive =
      prev.state === "working" ||
      prev.state === "thinking" ||
      prev.state === "compacting" ||
      prev.state === "waiting";
    const nextSeq = ++seqRef.current;

    if (state === "idle" && wasLive && (lastRunState === "completed" || verified)) {
      setReaction({
        id: JSON.stringify(["state-verified", seedId, prev.runId ?? "", nextSeq]),
        kind: "verified",
      });
      return;
    }
    if (state === "waiting" && prev.state !== "waiting") {
      setReaction({
        id: JSON.stringify(["state-waiting", seedId, activeRunId ?? "", nextSeq]),
        kind: "waiting",
      });
      return;
    }
    if (state === "failed" && prev.state !== "failed") {
      setReaction({
        id: JSON.stringify(["state-failure", seedId, prev.runId ?? activeRunId ?? "", nextSeq]),
        kind: "failure",
      });
      return;
    }
    if (state === "working" && (prev.state === "idle" || (activeRunId && activeRunId !== prev.runId))) {
      setReaction({
        id: JSON.stringify(["state-assigned", seedId, activeRunId ?? "", nextSeq]),
        kind: "assigned",
      });
    }
  }, [seedId, state, lastRunState, activeRunId, verified]);

  return reaction;
}

/** Deterministic 0–3.59s offset so several bots never animate in lockstep. */
export function motionPhase(seed: string): number {
  let hash = 2166136261;
  for (let index = 0; index < seed.length; index += 1) {
    hash ^= seed.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return ((hash >>> 0) % 360) / 100;
}
