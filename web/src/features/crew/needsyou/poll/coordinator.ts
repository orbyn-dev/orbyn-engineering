// Shared visibility-aware polling and in-flight deduplication for Crew Needs-you,
// held-command approvals, and desktop notifications.
import { request } from "../../../../api/client";
import type { AutopilotHeldList } from "../../../../generated/AutopilotHeldList";
import type { NeedsYouList } from "../../../../generated/NeedsYouList";
import { crewApi } from "../../autopilot/approvals/api";

/** Short snapshot TTL for `crewApi.held` so concurrent/staggered mounts and polls share one read. */
export const HELD_CACHE_TTL_MS = 2_500;

/** Recent snapshot window for `GET /api/crew/needs-you` reuse by notifications when `useNeedsYou` just read. */
export const NEEDS_YOU_REUSE_MS = 5_000;

const isDocumentHidden = (): boolean => typeof document !== "undefined" && document.visibilityState === "hidden";

function createAbortError(): Error {
  if (typeof DOMException !== "undefined") {
    return new DOMException("The operation was aborted.", "AbortError");
  }
  const error = new Error("The operation was aborted.");
  error.name = "AbortError";
  return error;
}

interface InFlightEntry<T> {
  promise: Promise<T>;
  controller: AbortController;
  activeCallers: number;
  fetchRef: typeof globalThis.fetch;
}

interface SnapshotEntry<T> {
  value: T;
  fetchedAt: number;
  fetchRef: typeof globalThis.fetch;
}

interface FetchOptions {
  force?: boolean;
  maxAgeMs?: number;
}

interface SharedResource<T> {
  fetch(signal?: AbortSignal, options?: FetchOptions): Promise<T>;
  getRecent(maxAgeMs: number): T | null;
  invalidate(): void;
  subscribe(listener: (value: T) => void): () => void;
  reset(): void;
}

function attachCaller<T>(entry: InFlightEntry<T>, signal: AbortSignal | undefined, onLastAbort: () => void): Promise<T> {
  if (signal?.aborted) return Promise.reject(createAbortError());
  entry.activeCallers += 1;
  return new Promise<T>((resolve, reject) => {
    let settled = false;
    const onAbort = () => {
      if (settled) return;
      settled = true;
      entry.activeCallers -= 1;
      if (entry.activeCallers <= 0) {
        onLastAbort();
        entry.controller.abort();
      }
      reject(createAbortError());
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    entry.promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        signal?.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (error: unknown) => {
        if (settled) return;
        settled = true;
        signal?.removeEventListener("abort", onAbort);
        reject(error);
      },
    );
  });
}

function createSharedResource<T>(load: (signal: AbortSignal) => Promise<T>, defaultTtlMs: number): SharedResource<T> {
  let generation = 0;
  let inFlight: InFlightEntry<T> | null = null;
  let snapshot: SnapshotEntry<T> | null = null;
  const listeners = new Set<(value: T) => void>();

  return {
    fetch(signal?: AbortSignal, options?: FetchOptions): Promise<T> {
      if (signal?.aborted) return Promise.reject(createAbortError());
      const currentFetch = globalThis.fetch;
      const ttl = options?.force ? 0 : (options?.maxAgeMs ?? defaultTtlMs);
      if (ttl > 0 && snapshot && snapshot.fetchRef === currentFetch && Date.now() - snapshot.fetchedAt < ttl) {
        return Promise.resolve(snapshot.value);
      }
      if (!options?.force && inFlight && !inFlight.controller.signal.aborted && inFlight.fetchRef === currentFetch) {
        const current = inFlight;
        return attachCaller(current, signal, () => {
          if (inFlight === current) inFlight = null;
        });
      }

      const controller = new AbortController();
      const entryGeneration = generation;
      const entry: InFlightEntry<T> = {
        promise: Promise.resolve() as Promise<T>,
        controller,
        activeCallers: 0,
        fetchRef: currentFetch,
      };
      entry.promise = load(controller.signal).then(
        (value) => {
          if (inFlight === entry) inFlight = null;
          if (entryGeneration === generation && entry.fetchRef === globalThis.fetch) {
            snapshot = { value, fetchedAt: Date.now(), fetchRef: entry.fetchRef };
            for (const listener of listeners) listener(value);
          }
          return value;
        },
        (error: unknown) => {
          if (inFlight === entry) inFlight = null;
          throw error;
        },
      );
      inFlight = entry;
      return attachCaller(entry, signal, () => {
        if (inFlight === entry) inFlight = null;
      });
    },

    getRecent(maxAgeMs: number): T | null {
      if (!snapshot || snapshot.fetchRef !== globalThis.fetch) return null;
      return Date.now() - snapshot.fetchedAt < maxAgeMs ? snapshot.value : null;
    },

    invalidate(): void {
      generation += 1;
      snapshot = null;
      inFlight = null;
    },

    subscribe(listener: (value: T) => void): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    reset(): void {
      generation += 1;
      snapshot = null;
      inFlight = null;
      listeners.clear();
    },
  };
}

const heldResource = createSharedResource<AutopilotHeldList>(
  (signal) => crewApi.held(signal),
  HELD_CACHE_TTL_MS,
);

const needsYouResource = createSharedResource<NeedsYouList>(
  (signal) => request<NeedsYouList>("GET", "/api/crew/needs-you", undefined, signal),
  0,
);

let activeNeedsYouSubscribers = 0;

/** Tracks an active `useNeedsYou` mount so `useCrewNotifications` skips redundant polls while visible. */
export function registerNeedsYouSubscriber(): () => void {
  activeNeedsYouSubscribers += 1;
  let active = true;
  return () => {
    if (!active) return;
    active = false;
    activeNeedsYouSubscribers = Math.max(0, activeNeedsYouSubscribers - 1);
  };
}

export function hasActiveNeedsYouSubscriber(): boolean {
  return activeNeedsYouSubscribers > 0;
}

/** Shared `crewApi.held` read with in-flight deduplication and short TTL snapshot cache. */
export function fetchHeld(signal?: AbortSignal, options?: FetchOptions): Promise<AutopilotHeldList> {
  return heldResource.fetch(signal, options);
}

/** Invalidates the cached `crewApi.held` snapshot after writes (approve, deny, dismiss) or manual retry. */
export function invalidateHeldCache(): void {
  heldResource.invalidate();
}

/** Shared `GET /api/crew/needs-you` read with in-flight deduplication and snapshot broadcast. */
export function fetchNeedsYouList(signal?: AbortSignal, options?: FetchOptions): Promise<NeedsYouList> {
  return needsYouResource.fetch(signal, options);
}

export function getRecentNeedsYouSnapshot(maxAgeMs: number): NeedsYouList | null {
  return needsYouResource.getRecent(maxAgeMs);
}

export function subscribeNeedsYouSnapshot(listener: (list: NeedsYouList) => void): () => void {
  return needsYouResource.subscribe(listener);
}

export function invalidateNeedsYouSnapshot(): void {
  needsYouResource.invalidate();
}

/** Resets all coordinator state; intended for unit tests. */
export function resetPollCoordinator(): void {
  heldResource.reset();
  needsYouResource.reset();
  activeNeedsYouSubscribers = 0;
}

/**
 * Interval-based polling that pauses while `document.visibilityState === "hidden"`,
 * triggers a single coalesced refresh on `visibilitychange` back to `"visible"`,
 * and guards against overlapping refresh cycles.
 */
export function startVisibilityPoll(
  intervalMs: number,
  onTick: () => void | Promise<unknown>,
): () => void {
  let stopped = false;
  let inFlight = false;
  let timer: ReturnType<typeof setInterval> | undefined;
  let hiddenSince = isDocumentHidden();

  const run = () => {
    if (stopped || isDocumentHidden() || inFlight) return;
    inFlight = true;
    let result: void | Promise<unknown>;
    try {
      result = onTick();
    } catch {
      inFlight = false;
      return;
    }
    Promise.resolve(result)
      .catch(() => undefined)
      .finally(() => {
        inFlight = false;
      });
  };

  const stopTimer = () => {
    if (timer !== undefined) {
      clearInterval(timer);
      timer = undefined;
    }
  };

  const startTimer = () => {
    if (stopped || timer !== undefined || isDocumentHidden()) return;
    timer = setInterval(run, intervalMs);
  };

  const onVisibilityChange = () => {
    if (stopped) return;
    if (isDocumentHidden()) {
      hiddenSince = true;
      stopTimer();
      return;
    }
    const wasHidden = hiddenSince;
    hiddenSince = false;
    startTimer();
    if (wasHidden) run();
  };

  startTimer();
  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibilityChange);
  }

  return () => {
    stopped = true;
    stopTimer();
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", onVisibilityChange);
    }
  };
}

/**
 * Timeout-based polling (initial delay + post-completion interval) that pauses while hidden,
 * triggers one coalesced tick when returning to `"visible"`, and stops if `onTick` returns `false`.
 */
export function startVisibilityTimeoutPoll(options: {
  initialDelayMs: number;
  intervalMs: number;
  onTick: () => Promise<boolean | void> | boolean | void;
}): () => void {
  let stopped = false;
  let inFlight = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let hiddenSince = isDocumentHidden();

  const clearTimer = () => {
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
  };

  const schedule = (delayMs: number) => {
    if (stopped || isDocumentHidden() || timer !== undefined) return;
    timer = setTimeout(() => {
      timer = undefined;
      run();
    }, delayMs);
  };

  const stop = () => {
    if (stopped) return;
    stopped = true;
    clearTimer();
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", onVisibilityChange);
    }
  };

  const run = () => {
    if (stopped || isDocumentHidden() || inFlight) return;
    inFlight = true;
    Promise.resolve()
      .then(() => options.onTick())
      .then((keepGoing) => {
        inFlight = false;
        if (stopped) return;
        if (keepGoing === false) {
          stop();
          return;
        }
        if (!isDocumentHidden()) schedule(options.intervalMs);
      })
      .catch(() => {
        inFlight = false;
        if (!stopped && !isDocumentHidden()) schedule(options.intervalMs);
      });
  };

  const onVisibilityChange = () => {
    if (stopped) return;
    if (isDocumentHidden()) {
      hiddenSince = true;
      clearTimer();
      return;
    }
    const wasHidden = hiddenSince;
    hiddenSince = false;
    if (wasHidden) {
      clearTimer();
      run();
    } else {
      schedule(options.intervalMs);
    }
  };

  schedule(options.initialDelayMs);
  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibilityChange);
  }

  return stop;
}
