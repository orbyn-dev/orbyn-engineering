// The scoped preferences client: one read and one compare-and-set write, shared by every
// screen that saves a preference (Settings and the composer's quiet path switch).
import { ApiFailure, request } from "./client";
import type { PreferenceView } from "./types";
import type { ScopedPreferenceRow } from "../generated/ScopedPreferenceRow";
import type { ScopedPreferencesResult } from "../generated/ScopedPreferencesResult";

interface BatchableQuery {
  scope: Record<string, unknown>;
  keys: string[];
}

interface PendingCaller {
  keys: readonly string[];
  signal?: AbortSignal;
  aborted: boolean;
  cleanup: () => void;
  resolve: (result: ScopedPreferencesResult) => void;
  reject: (error: unknown) => void;
}

interface PendingBatch {
  scope: Record<string, unknown>;
  callers: PendingCaller[];
  /** Marked true when a write starts after this batch was queued so it never shares a flight with post-write reads. */
  detached: boolean;
}

const pendingBatches = new Map<string, PendingBatch>();

const abortError = () => new DOMException("The request was aborted.", "AbortError");

function copyOf<T>(value: T): T {
  try {
    return structuredClone(value);
  } catch {
    return value;
  }
}

function canonicalJson(value: unknown): string {
  if (value === undefined) return "null";
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map((entry) => (entry === undefined ? "null" : canonicalJson(entry))).join(",")}]`;
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, entry]) => entry !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return `{${entries.map(([key, entry]) => `${JSON.stringify(key)}:${canonicalJson(entry)}`).join(",")}}`;
}

function parseBatchableQuery(body: unknown): BatchableQuery | null {
  if (typeof body !== "object" || body === null || Array.isArray(body)) return null;
  const record = body as Record<string, unknown>;
  for (const key of Object.keys(record)) {
    if (key !== "scope" && key !== "keys") return null;
  }
  const { scope, keys } = record;
  if (typeof scope !== "object" || scope === null || Array.isArray(scope)) return null;
  // On the server, an empty `keys` list means "return all preference definitions", so keep it unbatched.
  if (!Array.isArray(keys) || keys.length === 0 || !keys.every((key): key is string => typeof key === "string")) return null;
  return { scope: scope as Record<string, unknown>, keys };
}

function flushBatch(scopeKey: string, batch: PendingBatch): void {
  if (pendingBatches.get(scopeKey) === batch) pendingBatches.delete(scopeKey);
  const active = batch.callers.filter((caller) => !caller.aborted);
  if (active.length === 0) return;

  const mergedKeys: string[] = [];
  const seen = new Set<string>();
  for (const caller of active) {
    for (const key of caller.keys) {
      if (!seen.has(key)) {
        seen.add(key);
        mergedKeys.push(key);
      }
    }
  }

  const controller = new AbortController();
  let remaining = active.length;
  for (const caller of active) {
    caller.cleanup();
    if (caller.signal) {
      const onInFlightAbort = () => {
        if (caller.aborted) return;
        caller.aborted = true;
        caller.cleanup();
        remaining -= 1;
        if (remaining === 0) controller.abort();
        caller.reject(abortError());
      };
      caller.signal.addEventListener("abort", onInFlightAbort, { once: true });
      caller.cleanup = () => caller.signal?.removeEventListener("abort", onInFlightAbort);
    } else {
      caller.cleanup = () => undefined;
    }
  }

  // Detached pre-write batches bypass singleFlight (`fresh: true`) while still marking `share: true`
  // so transport.ts treats this read-shaped POST as a read rather than a write that clears shared reads.
  const requestOptions = batch.detached ? { share: true, fresh: true } : { share: true };
  request<ScopedPreferencesResult>(
    "POST",
    "/api/settings/preferences/query",
    { scope: batch.scope, keys: mergedKeys },
    controller.signal,
    requestOptions,
  ).then(
    (result) => {
      const rowsByKey = result && Array.isArray(result.rows)
        ? new Map<string, ScopedPreferenceRow>(result.rows.map((row) => [row.key, row]))
        : null;
      const live = active.filter((caller) => !caller.aborted);
      const isolate = live.length > 1;
      for (let index = 0; index < live.length; index += 1) {
        const caller = live[index]!;
        caller.cleanup();
        if (!rowsByKey) {
          caller.resolve(isolate && index > 0 ? copyOf(result) : result);
          continue;
        }
        const rows: ScopedPreferenceRow[] = [];
        for (const key of caller.keys) {
          const row = rowsByKey.get(key);
          if (row) rows.push(row);
        }
        const sliced: ScopedPreferencesResult = { catalog: result.catalog, rows };
        caller.resolve(isolate && index > 0 ? copyOf(sliced) : sliced);
      }
    },
    (error: unknown) => {
      const live = active.filter((caller) => !caller.aborted);
      if (live.length > 1 && error instanceof ApiFailure && error.status === 400) {
        // One caller in the batch may have asked for a key an older service does not recognize;
        // replay each caller on its own so valid siblings still render while only the bad key fails.
        for (const caller of live) {
          caller.cleanup();
          request<ScopedPreferencesResult>(
            "POST",
            "/api/settings/preferences/query",
            { scope: batch.scope, keys: [...caller.keys] },
            caller.signal,
            requestOptions,
          ).then(caller.resolve, caller.reject);
        }
        return;
      }
      for (const caller of live) {
        caller.cleanup();
        caller.reject(error);
      }
    },
  );
}

/** The plain preference rows, for the device or for one project. Reads made together share one request. */
export function readPreferences(projectId: string | null = null, signal?: AbortSignal) {
  const path = projectId === null ? "/api/preferences" : `/api/preferences?project_id=${encodeURIComponent(projectId)}`;
  return request<PreferenceView[]>("GET", path, undefined, signal, { share: true });
}

/**
 * A read-shaped POST: concurrent calls within the same microtask for the same scope coalesce
 * into one request with the union of requested keys, then slice rows back per caller.
 */
export function queryPreferences(body: unknown, signal?: AbortSignal): Promise<ScopedPreferencesResult> {
  if (signal?.aborted) return Promise.reject(abortError());
  const parsed = parseBatchableQuery(body);
  if (!parsed) {
    return request<ScopedPreferencesResult>("POST", "/api/settings/preferences/query", body, signal, { share: true });
  }
  const scopeSnapshot = copyOf(parsed.scope);
  const keysSnapshot = [...parsed.keys];
  const scopeKey = canonicalJson(scopeSnapshot);
  return new Promise<ScopedPreferencesResult>((resolve, reject) => {
    let batch = pendingBatches.get(scopeKey);
    if (!batch) {
      batch = { scope: scopeSnapshot, callers: [], detached: false };
      pendingBatches.set(scopeKey, batch);
      const scheduled = batch;
      queueMicrotask(() => flushBatch(scopeKey, scheduled));
    }
    const caller: PendingCaller = {
      keys: keysSnapshot,
      signal,
      aborted: false,
      cleanup: () => undefined,
      resolve,
      reject,
    };
    if (signal) {
      const onQueuedAbort = () => {
        if (caller.aborted) return;
        caller.aborted = true;
        caller.cleanup();
        reject(abortError());
      };
      signal.addEventListener("abort", onQueuedAbort, { once: true });
      caller.cleanup = () => signal.removeEventListener("abort", onQueuedAbort);
    }
    batch.callers.push(caller);
  });
}

export function updatePreferences(body: unknown) {
  // Reads queued before a write must not coalesce with reads queued after it (either in batching or singleFlight).
  for (const batch of pendingBatches.values()) batch.detached = true;
  pendingBatches.clear();
  return request<ScopedPreferencesResult>("PUT", "/api/settings/preferences", body);
}
