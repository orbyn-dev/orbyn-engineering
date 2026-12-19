import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../api/client";
import { isKeptFresh, readKept, writeKept } from "./keptData";
import { asBackground } from "../api/lanes";
import { useRefreshOn } from "./dataRefresh";

export type AsyncState<T> =
  | { status: "loading"; data: null; error: null; refreshing: boolean }
  | { status: "error"; data: T | null; error: ApiFailure; refreshing: boolean }
  | { status: "ready"; data: T; error: null; refreshing: boolean };

export function toFailure(error: unknown): ApiFailure {
  return error instanceof ApiFailure
    ? error
    : new ApiFailure("unexpected", "Something went wrong.", 0);
}

export function isAbortError(error: unknown): boolean {
  return (error instanceof DOMException || error instanceof Error) && error.name === "AbortError";
}

/** Deep equality for JSON reads: an unchanged quiet answer keeps the state object, so its screen does not re-render. */
export function sameJson(previous: unknown, next: unknown): boolean {
  return JSON.stringify(previous) === JSON.stringify(next);
}

/**
 * One read owned by a screen. `key` is the resource identity: changing it drops
 * the old data. A result is applied only while its generation is current, so a
 * slow earlier response can never overwrite a later one. A key read before shows
 * its last good data at once as `ready` with `refreshing` true, and the read runs
 * again; only a key with nothing kept starts as `loading`. Keeping is opt-in
 * (`keep: true`) for the reads a screen wants to show again at once; files, diffs,
 * documents and anything that must be fresh before it is acted on never keep.
 */
export interface AsyncOptions<T = unknown> {
  /** Set false to keep the hook idle without firing `load` until enabled becomes true. */
  enabled?: boolean;
  keep?: boolean;
  /** When `keep: true`, skip the initial mount reload if the kept value is younger than `staleMs`. */
  staleMs?: number;
  /** No prior answer is safe without a new read (for example, unbound engine-account limits).
   * Clears data while any read runs and reports background errors too. Overrides `keep`. */
  fresh?: boolean;
  /** With `fresh`: a person's own refresh keeps the figures on screen while it runs and after it fails (the error
   * is reported beside them), instead of blanking them. Event and mount reads still blank. */
  keepOnManual?: boolean;
  /** The service topics this read shows. A matching `data_changed` reads it again in the background. */
  refreshOn?: (what: string) => boolean;
  /** When the new data equals the data already shown, keep the current state object instead of updating it. */
  equal?: (previous: T, next: T) => boolean;
}

/** What a read is told about why it runs, so a loader can choose its lane or ask the service for a real read. */
export interface LoadContext {
  /** An event, not the person, asked: no loading state and no error over data already shown. */
  background: boolean;
  /** The person pressed a refresh control: read now, whatever the service has kept. */
  force: boolean;
}

const startState = <T,>(key: string, keep: boolean, staleMs = 0, enabled = true): AsyncState<T> => {
  const data = keep ? readKept<T>(key) : undefined;
  return data === undefined
    ? { status: "loading", data: null, error: null, refreshing: enabled }
    : { status: "ready", data, error: null, refreshing: enabled && !isKeptFresh(key, staleMs) };
};

export function useAsync<T>(key: string, load: (signal: AbortSignal, context: LoadContext) => Promise<T>, options: AsyncOptions<T> = {}) {
  const keep = options.keep === true && options.fresh !== true;
  const staleMs = options.staleMs ?? 0;
  const enabled = options.enabled !== false;
  const [state, setState] = useState<AsyncState<T>>(() => startState<T>(key, keep, staleMs, enabled));
  const keyRef = useRef(key);
  const keepRef = useRef(keep);
  const staleMsRef = useRef(staleMs);
  const enabledRef = useRef(enabled);
  const freshRef = useRef(options.fresh === true);
  const manualRef = useRef(options.keepOnManual === true);
  const equalRef = useRef(options.equal);
  useLayoutEffect(() => {
    keyRef.current = key;
    keepRef.current = keep;
    staleMsRef.current = staleMs;
    enabledRef.current = enabled;
    freshRef.current = options.fresh === true;
    manualRef.current = options.keepOnManual === true;
    equalRef.current = options.equal;
  });
  const generation = useRef(0);
  const controller = useRef<AbortController | null>(null);
  const loader = useRef(load);
  useLayoutEffect(() => {
    loader.current = load;
  });

  const foreground = useRef(false);
  const eventWaiting = useRef(false);
  const settled = () => {
    foreground.current = false;
    if (eventWaiting.current) {
      eventWaiting.current = false;
      // The follow-up holds the lane like a person's read: a tick during it waits for it instead of cutting it short.
      void runRef.current({ background: true, force: false }, true);
    }
  };
  const runRef = useRef<(context: LoadContext, holdsLane?: boolean) => Promise<void>>(() => Promise.resolve());
  const run = useCallback((context: LoadContext, holdsLane = false) => {
    // A person's read is on its way and will show its own result; an event must not cut it short,
    // but it may mean that result is already old, so one read follows it.
    if (context.background && foreground.current) {
      eventWaiting.current = true;
      return Promise.resolve();
    }
    foreground.current = holdsLane || !context.background;
    const id = ++generation.current;
    const asked = keyRef.current;
    controller.current?.abort();
    const abort = new AbortController();
    controller.current = abort;
    // An event-driven read shows nothing while it runs.
    const blanks = freshRef.current && !(manualRef.current && context.force);
    if (blanks) setState({ status: "loading", data: null, error: null, refreshing: true });
    else if (!context.background) setState((previous) => ({ ...previous, refreshing: true }));
    const started = context.background ? asBackground(() => loader.current(abort.signal, context)) : loader.current(abort.signal, context);
    return started.then(
      (data) => {
        if (id === generation.current) {
          settled();
          // A queued event may have started a newer fresh read while settling.
          if (freshRef.current && id !== generation.current) return;
          if (keepRef.current) writeKept(asked, data);
          setState((previous) => {
            if (previous.status === "ready" && equalRef.current?.(previous.data, data)) {
              return previous.refreshing ? { ...previous, refreshing: false } : previous;
            }
            return { status: "ready", data, error: null, refreshing: false };
          });
        }
      },
      (error: unknown) => {
        if (id !== generation.current) return;
        // A cancellation this screen did not cause, such as a request it joined whose owner's screen went
        // away: nothing answers it and nothing failed. The lane still has to be released, or an event
        // parked behind the read waits forever and later events only set eventWaiting. A cancellation from
        // this screen's own cleanup or a newer read already failed the generation check above.
        if (isAbortError(error)) {
          settled();
          return;
        }
        settled();
        if (freshRef.current && id !== generation.current) return;
        // A read an event started never replaces what is on screen with an error.
        if (context.background && !freshRef.current) {
          setState((previous) =>
            previous.status === "ready" && previous.refreshing ? { ...previous, refreshing: false } : previous,
          );
          return;
        }
        setState((previous) => ({
          status: "error",
          data: blanks ? null : previous.data,
          error: toFailure(error),
          refreshing: false,
        }));
      },
    );
  }, []);
  useLayoutEffect(() => {
    runRef.current = run;
  });
  const reload = useCallback(() => run({ background: false, force: false }), [run]);
  /** The person asked for a real read. */
  const reloadNow = useCallback(() => run({ background: false, force: true }), [run]);
  /** Reads again the way an event does: no loading state, never an error over data on screen, and behind a person's read. */
  const refreshQuietly = useCallback(() => run({ background: true, force: false }), [run]);
  useRefreshOn(enabled ? options.refreshOn : undefined, () => {
    if (!enabledRef.current) return;
    return run({ background: true, force: false });
  });

  const firstKey = useRef(key);
  useEffect(() => {
    if (firstKey.current !== key) {
      firstKey.current = key;
      setState(startState<T>(key, keepRef.current, staleMsRef.current, enabled));
    }
    if (!enabled) return;
    const skip = keepRef.current && staleMsRef.current > 0 && isKeptFresh(key, staleMsRef.current);
    if (!skip) reload();
    return () => {
      generation.current += 1;
      foreground.current = false;
      eventWaiting.current = false;
      controller.current?.abort();
    };
  }, [key, reload, enabled]);

  // Bound to the key it was made for: a mutation that resolves after the screen moved to
  // another key must not put its answer under that key or on its screen.
  const setData = useCallback(
    (data: T) => {
      if (keep) writeKept(key, data);
      if (key !== keyRef.current) return;
      generation.current += 1;
      // A read in flight is now stale and will never settle, so release the lane as settled() does and run the one parked read.
      foreground.current = false;
      if (eventWaiting.current) {
        eventWaiting.current = false;
        void runRef.current({ background: true, force: false }, true);
      }
      setState({ status: "ready", data, error: null, refreshing: false });
    },
    [key, keep],
  );

  return { ...state, reload, reloadNow, refreshQuietly, setData };
}
