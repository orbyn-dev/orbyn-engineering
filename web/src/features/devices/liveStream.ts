/**
 * The production live screen of H20: a best-effort poll of the built `frame` action
 * (`POST /api/devices/{id}/actions` with `{"type":"frame"}`), which answers one PNG per call and no read-back.
 *
 * The stream only starts when `GET /api/devices/{id}` lists `frame`; without it it answers `null`, exactly like the
 * Planned live members do. One request is in flight at a time, the next starts 400 ms after the previous answer (about
 * one to two frames a second at most), a `device_busy` answer waits a second without counting as a failure, and a
 * hidden window does no frame work until it is visible again. Pointer, typing and agent state remain Planned and are
 * not part of this file.
 */
import { ApiFailure } from "../../api/client";
import type { DevicesApi } from "./contract";

/** A frame as this module passes it on; structurally the live screen's `DeviceLiveFrame`. */
export interface LiveScreenFrame {
  image: string;
  /** The agent's cursor, when one drove the frame. The poll never makes one up. */
  cursor?: { x: number; y: number };
}

/** What the view can tell the stream: pause while one of its writes runs, and hear when a started stream stops. */
export interface LiveStreamOptions {
  /** True while the view's one writer is busy. No new poll starts until it answers false again. */
  paused?: () => boolean;
  /** The stream stopped after it started (a terminal service answer or five failures in a row). Never called on abort. */
  onStopped?: () => void;
}

const FRAME_DELAY_MS = 400;
const BUSY_DELAY_MS = 1000;
const BUSY_CHECK_MS = 100;
const RETRY_DELAYS_MS = [1000, 2000, 4000, 8000] as const;
const GIVE_UP_AFTER = 5;
/** These answers will not heal by waiting: stop, and let the view offer Try again. */
const ENDING_CODES = new Set(["device_not_booted", "device_not_found", "person_required", "desktop_required"]);

/** Wired by `api.ts`, so this file never imports the client that imports the Planned surface. */
let source: (() => DevicesApi) | null = null;

export function setLiveDevicesApi(get: (() => DevicesApi) | null): void {
  source = get;
}

/** The frame request in flight per device id, so a person's write can wait for it instead of hitting `device_busy`. */
const inFlight = new Map<string, Promise<void>>();

/** Resolves once the frame request already in flight for this device (if any) has answered or failed. */
export async function whenLiveIdle(id: string): Promise<void> {
  await inFlight.get(id);
}

/** The installed client, for the live input module that shares this file's wiring. */
export const liveDevicesApi = (): DevicesApi | null => source?.() ?? null;

const codeOf = (error: unknown): string => {
  if (error instanceof ApiFailure) return error.code;
  if (typeof error === "object" && error !== null && "code" in error) {
    const code = (error as { code?: unknown }).code;
    return typeof code === "string" ? code : "";
  }
  return "";
};

/**
 * Start the poll. Resolves `null` when the service does not list `frame` (Planned) or on abort, `false` when the
 * capability read failed, `true` once the stream is running;
 * frames then arrive through `onFrame` until `signal` aborts. Failures that stop the stream are reported through
 * `options.onStopped`, because this promise has already answered by then.
 */
export async function streamDeviceFrames(
  id: string,
  onFrame: (frame: LiveScreenFrame) => void,
  signal?: AbortSignal,
  options: LiveStreamOptions = {},
): Promise<boolean | null> {
  if (signal?.aborted) return null;
  const api = source?.() ?? null;
  if (!api) return null;

  try {
    const detail = await api.detail(id, signal);
    if (signal?.aborted) return null;
    if (!Array.isArray(detail.actions) || !detail.actions.includes("frame")) return null;
  } catch {
    // An abort is not a failure. A failed capability read is: answer `false` so the view shows Try again instead of
    // "Starting the live screen..." forever.
    return signal?.aborted ? null : false;
  }

  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let wake: (() => void) | null = null;
  let onVisible: (() => void) | null = null;

  function release(): void {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
    const resume = wake;
    wake = null;
    resume?.();
  }

  function cleanup(): void {
    if (onVisible) {
      document.removeEventListener("visibilitychange", onVisible);
      onVisible = null;
    }
    release();
    signal?.removeEventListener("abort", abort);
  }

  function abort(): void {
    stopped = true;
    cleanup();
  }

  signal?.addEventListener("abort", abort, { once: true });

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => {
      if (stopped) {
        resolve();
        return;
      }
      wake = () => resolve();
      timer = setTimeout(() => {
        timer = null;
        wake = null;
        resolve();
      }, ms);
    });
  }

  function whenVisible(): Promise<void> {
    return new Promise((resolve) => {
      if (!document.hidden) {
        resolve();
        return;
      }
      wake = () => resolve();
      const check = () => {
        if (document.hidden) return;
        document.removeEventListener("visibilitychange", check);
        onVisible = null;
        wake = null;
        resolve();
      };
      onVisible = check;
      document.addEventListener("visibilitychange", check);
    });
  }

  const isPaused = (): boolean => {
    try {
      return options.paused?.() === true;
    } catch {
      return false;
    }
  };

  function stop(): void {
    if (stopped) return;
    stopped = true;
    cleanup();
    options.onStopped?.();
  }

  const poll = async (): Promise<void> => {
    let failures = 0;
    for (;;) {
      // The view's one writer owns the service's one-writer lock: no frame request may start beside a write.
      while (!stopped && isPaused()) await delay(BUSY_CHECK_MS);
      if (stopped) return;
      await whenVisible();
      if (stopped) return;

      let wait = FRAME_DELAY_MS;
      try {
        const request = api.act(id, { type: "frame" });
        const tracked: Promise<void> = request.then(() => undefined, () => undefined).then(() => {
          if (inFlight.get(id) === tracked) inFlight.delete(id);
        });
        inFlight.set(id, tracked);
        const answer = await request;
        if (stopped) return;
        failures = 0;
        // A frame that arrives after the window hid is not drawn; the next poll waits for visibility.
        if (typeof answer?.image === "string" && answer.image.length > 0 && !document.hidden) {
          onFrame({ image: answer.image });
        }
      } catch (error) {
        if (stopped) return;
        const code = codeOf(error);
        if (code === "device_busy") {
          wait = BUSY_DELAY_MS;
        } else if (ENDING_CODES.has(code)) {
          stop();
          return;
        } else {
          failures += 1;
          if (failures >= GIVE_UP_AFTER) {
            stop();
            return;
          }
          wait = RETRY_DELAYS_MS[failures - 1] ?? RETRY_DELAYS_MS[RETRY_DELAYS_MS.length - 1]!;
        }
      }
      await delay(wait);
    }
  };

  void poll().catch(stop);
  return true;
}
