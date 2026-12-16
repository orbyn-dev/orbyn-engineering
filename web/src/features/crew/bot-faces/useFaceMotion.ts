import { useEffect, useRef } from "react";
import type { BotReaction, BotState } from "./types";

let visibility: IntersectionObserver | undefined;
const visibleFaces = new Set<HTMLElement>();
function syncWindowVisibility() {
  for (const node of visibleFaces) node.toggleAttribute("data-background", document.visibilityState === "hidden");
}

/** One observer per window, including long transcript and sidebar lists. */
export function useFaceMotion(enabled: boolean, state: BotState, reaction?: BotReaction) {
  const root = useRef<HTMLSpanElement>(null);
  const consumed = useRef(new Set<string>());
  const id = reaction?.id;
  const kind = reaction?.kind;
  // A queued recipient can start work during the paired gesture. Keep both halves in sync.
  const motionState = (kind === "send" || kind === "receive") && state !== "waiting" && state !== "failed" ? "idle" : state;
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
          if (!entry.isIntersecting) delete target.dataset.reaction;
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
    if (!node || !kind || !id) return;
    const key = JSON.stringify([id, kind]);
    if (consumed.current.has(key)) return;
    consumed.current.add(key);
    if (consumed.current.size > 64) consumed.current.delete(consumed.current.values().next().value!);
    if (!enabled || motionState === "failed" || node.hasAttribute("data-offscreen")
      || document.visibilityState === "hidden" || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    if (kind === "look-up" ? motionState !== "waiting" : motionState === "waiting") return;
    if (kind === "success" && motionState !== "idle") return;
    if (kind === "focus" && motionState !== "working") return;
    node.dataset.reaction = kind;
    const stop = () => { delete node.dataset.reaction; };
    const timer = window.setTimeout(stop, kind === "send" || kind === "receive" ? 360 : 700);
    document.addEventListener("visibilitychange", stop);
    return () => {
      stop();
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", stop);
    };
  }, [enabled, motionState, id, kind]);
  return root;
}
