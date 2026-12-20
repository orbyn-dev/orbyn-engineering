import { useEffect, useRef, useState } from "react";
import { followTopic } from "../../api/streamHub";
import { useNow } from "../../lib/useNow";
export { useWaited as useAfter } from "../../lib/motion";

/** A wait the service asked for: how long, counted from when the answer arrived. */
export interface Wait {
  seconds: number;
  at: number;
}

/** True while the document is visible; false while its tab is hidden. */
export function useDocumentVisible(): boolean {
  const [visible, setVisible] = useState(() => !document.hidden);
  useEffect(() => {
    const onChange = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);
  return visible;
}

/** Follows an account stream topic while `enabled`, true while it is live so the caller polls only otherwise. */
export function useAccountTopic<T>(topic: string, enabled: boolean, onFrame: (event: T) => void): boolean {
  const [live, setLive] = useState(false);
  const frame = useRef(onFrame);
  frame.current = onFrame;
  useEffect(() => {
    if (!enabled) {
      setLive(false);
      return;
    }
    let stopped = false;
    const stop = followTopic(topic, {
      frames: (events) => {
        if (!stopped) events.forEach((event) => frame.current(event as T));
      },
      status: (status) => { if (!stopped) setLive(status === "live"); },
      closed: () => { if (!stopped) setLive(false); },
      resync: () => { if (!stopped) setLive(false); },
    }, () => () => undefined);
    return () => {
      stopped = true;
      stop();
    };
  }, [topic, enabled]);
  return live;
}

/** Seconds left of `wait`, ticking once a second while it runs. Null when there is none. */
export function useCountdown(wait: Wait | null): number | null {
  const until = wait ? wait.at + wait.seconds * 1000 : null;
  const now = useNow(until !== null && Date.now() < until, 1000);
  if (until === null) return null;
  return Math.max(0, Math.ceil((until - Math.max(now, wait ? wait.at : 0)) / 1000));
}

/**
 * Polls `task` every `intervalMs` while `enabled` is true and the document is visible.
 * Pauses the interval while `document.hidden` is true, runs an immediate poll on
 * `visibilitychange` returning visible, and skips overlapping async calls.
 */
export function useVisibilityPoll(
  enabled: boolean,
  intervalMs: number,
  task: (isActive: () => boolean) => unknown,
): void {
  const taskRef = useRef(task);
  taskRef.current = task;

  useEffect(() => {
    if (!enabled) return;
    let timer: ReturnType<typeof setInterval> | null = null;
    let inFlight = false;
    let active = true;

    const poll = () => {
      if (!active || document.hidden || inFlight) return;
      inFlight = true;
      void Promise.resolve(taskRef.current(() => active)).finally(() => {
        inFlight = false;
      });
    };

    const start = () => {
      if (timer !== null || document.hidden) return;
      timer = setInterval(poll, intervalMs);
    };

    const stop = () => {
      if (timer === null) return;
      clearInterval(timer);
      timer = null;
    };

    const onVisibilityChange = () => {
      if (document.hidden) {
        stop();
      } else {
        poll();
        start();
      }
    };

    start();
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      active = false;
      stop();
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [enabled, intervalMs]);
}
