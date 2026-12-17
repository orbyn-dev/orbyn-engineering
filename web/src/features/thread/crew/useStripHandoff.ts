import { useLayoutEffect, useRef, useState } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { eligiblePair, type LiveHandoff } from "./liveHandoff";

// A strip remount or a settings change must not replay an event skipped on receipt.
const consumed = new WeakSet<LiveHandoff>();

/** The handoff's attempt identity: W5's explicit attempt id, or the task id for older payloads. */
export function handoffAttempt(pair: Pick<LiveHandoff, "attempt_id" | "task_id">): string {
  return pair.attempt_id?.trim() || pair.task_id;
}

export function useStripHandoff(bots: readonly DelegatedBotSummary[], pair: LiveHandoff | undefined, animated: boolean) {
  const root = useRef<HTMLDivElement>(null);
  const [playing, setPlaying] = useState<LiveHandoff>();
  const eligible = !!pair && animated && eligiblePair(bots, pair);
  useLayoutEffect(() => {
    if (!pair || consumed.has(pair)) return;
    consumed.add(pair);
    const strip = root.current;
    if (!eligible || !strip || document.visibilityState !== "visible" || typeof IntersectionObserver === "undefined"
      || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const ids = [pair.sender_bot_id, pair.recipient_bot_id];
    const faces = Array.from(strip.querySelectorAll<HTMLElement>("[data-bot-strip-id]"))
      .filter((node) => ids.includes(node.dataset.botStripId!))
      .map((node) => node.querySelector<HTMLElement>(".bf-root"));
    if (faces.length !== 2 || !faces[0] || !faces[1]) return;
    // Wait for both initial intersections, including a recipient first mounted by this update.
    // Never wait for a hidden bot to scroll into view.
    let stopped = false;
    const visible = new Set<Element>();
    const stop = () => {
      stopped = true;
      observer.disconnect();
      setPlaying(undefined);
    };
    const observer = new IntersectionObserver((entries) => {
      if (stopped) return;
      for (const entry of entries) {
        if (!entry.isIntersecting || entry.intersectionRatio < 1) return stop();
        visible.add(entry.target);
      }
      if (visible.size === 2) {
        if (performance.now() - pair.received > 300 || faces.some((face) => !face?.isConnected ||
          face.hasAttribute("data-offscreen") || getComputedStyle(face).visibility !== "visible")) return stop();
        setPlaying(pair);
      }
    }, { threshold: 1 });
    observer.observe(faces[0]);
    observer.observe(faces[1]);
    document.addEventListener("visibilitychange", stop);
    const timer = window.setTimeout(stop, 1000);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", stop);
      stop();
    };
  }, [pair, eligible]);
  const reaction = (id: string) => {
    if (!eligible || !playing || playing !== pair) return;
    const side = id === playing.sender_bot_id ? "sender" : id === playing.recipient_bot_id ? "recipient" : null;
    if (side) {
      const attempt = handoffAttempt(playing);
      return {
        kind: "handoff",
        side,
        // Strip rows are stacked vertically, so the sender glances down at the recipient row.
        direction: "down",
        id: JSON.stringify([playing.threadId, playing.task_id, attempt]),
        attempt,
      } as const;
    }
  };
  return { root, reaction };
}
