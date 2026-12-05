import { useCallback, useEffect, useState } from "react";
import { screenshotSrc } from "./model";
import { devicesLivePlannedApi, usePlannedApiVersion, type DevicePoint } from "./planned";
import { useApiVersion } from "./api";

export interface LiveShot { src: string; cursor?: DevicePoint }

/** One fraction of the screen: clamped to 0..1, a non-number is the middle. */
export const fraction = (value: number): number => Math.min(1, Math.max(0, Number.isFinite(value) ? value : 0.5));

export interface LiveScreen {
  /** The latest frame that was a real PNG; nothing else is ever drawn. */
  live: LiveShot | null;
  /** The stream started: the detail listed `frame`. */
  streaming: boolean;
  /** A started stream ended (a terminal answer or five failures), or the capability read failed. */
  stopped: boolean;
  /** `null` until the service has said whether it lists `frame`; then true or false (false is the Planned note). */
  listed: boolean | null;
  /** Clear the frame and the stopped note and start the stream again. */
  retry(): void;
}

interface Options {
  /** True while the view's one writer is busy; no frame request starts beside a write. */
  paused?: () => boolean;
  /** Anything else that must restart the stream when it changes. */
  restartKey?: string;
}

/**
 * The live screen of one booted device: the docked tab and the floating window share this one poll
 * (`liveStream.ts` through the live members). It runs only while `active` and the owning component is mounted, so
 * unmounting (closing, docking, a device that stops being booted) aborts the poll and its timers.
 */
export function useLiveScreen(id: string, active: boolean, options: Options = {}): LiveScreen {
  const seen = useApiVersion();
  const plannedSeen = usePlannedApiVersion();
  const [live, setLive] = useState<LiveShot | null>(null);
  const [streaming, setStreaming] = useState(false);
  const [stopped, setStopped] = useState(false);
  const [listed, setListed] = useState<boolean | null>(null);
  const [attempt, setAttempt] = useState(0);
  const { paused, restartKey } = options;

  useEffect(() => {
    setLive(null);
    setStreaming(false);
    setStopped(false);
    setListed(null);
    if (!active) return;
    let alive = true;
    const controller = new AbortController();
    void devicesLivePlannedApi().stream(id, (frame) => {
      if (!alive) return;
      const src = screenshotSrc(frame.image);
      const cursor = frame.cursor && Number.isFinite(frame.cursor.x) && Number.isFinite(frame.cursor.y)
        ? { x: fraction(frame.cursor.x), y: fraction(frame.cursor.y) }
        : null;
      if (src) setLive({ src, ...(cursor ? { cursor } : {}) });
    }, controller.signal, {
      ...(paused ? { paused } : {}),
      onStopped: () => { if (alive) setStopped(true); },
    }).then(
      (started) => {
        if (!alive) return;
        setListed(started === null ? false : started === true ? true : null);
        if (started === true) setStreaming(true);
        else if (started === false) setStopped(true);
      },
      () => { if (alive) setStopped(true); },
    );
    return () => {
      alive = false;
      controller.abort();
    };
    // `paused` is read through the caller's ref, so its identity never restarts the stream.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id, active, seen, plannedSeen, restartKey, attempt]);

  const retry = useCallback(() => {
    setLive(null);
    setStreaming(false);
    setStopped(false);
    setAttempt((count) => count + 1);
  }, []);

  return { live, streaming, stopped, listed, retry };
}
