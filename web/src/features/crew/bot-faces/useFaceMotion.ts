import { useEffect, useRef } from "react";
import type { BotReaction, BotState } from "./types";

let visibility: IntersectionObserver | undefined;

/** One observer per window, including long transcript and sidebar lists. */
export function useFaceMotion(enabled: boolean, state: BotState, reaction?: BotReaction) {
  const root = useRef<HTMLSpanElement>(null);
  const consumed = useRef(new Set<string>());
  const id = reaction?.id;
  const kind = reaction?.kind;
  useEffect(() => {
    const node = root.current;
    if (!node || !enabled || typeof IntersectionObserver === "undefined") return;
    visibility ??= new IntersectionObserver((entries) => {
      for (const entry of entries) {
        const target = entry.target as HTMLElement;
        target.toggleAttribute("data-offscreen", !entry.isIntersecting);
        if (!entry.isIntersecting) delete target.dataset.reaction;
      }
    });
    visibility.observe(node);
    return () => {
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
    if (!enabled || state === "failed" || node.hasAttribute("data-offscreen")
      || document.visibilityState === "hidden" || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    if (kind === "look-up" ? state !== "waiting" : state === "waiting") return;
    if (kind === "success" && state !== "idle") return;
    if (kind === "focus" && state !== "working") return;
    node.dataset.reaction = kind;
    const stop = () => { delete node.dataset.reaction; };
    const timer = window.setTimeout(stop, 700);
    document.addEventListener("visibilitychange", stop);
    return () => {
      stop();
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", stop);
    };
  }, [enabled, state, id, kind]);
  return root;
}
