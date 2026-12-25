import type { Thread } from "../../api/types";

/** Deep equality over the plain JSON the API answers with: an unchanged poll compares equal at every key. */
export function sameData(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (a instanceof Date || b instanceof Date) {
    return a instanceof Date && b instanceof Date && Object.is(a.getTime(), b.getTime());
  }
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const left = a as Record<string, unknown>;
  const right = b as Record<string, unknown>;
  const keys = Object.keys(left);
  if (keys.length !== Object.keys(right).length) return false;
  for (const key of keys) {
    if (!Object.hasOwn(right, key) || !sameData(left[key], right[key])) return false;
  }
  return true;
}

let threadClock = 0;
const threadVersions = new Map<string, number>();

/** Claims the newest generation for a single-thread read (`refreshThread`). */
export function claimThread(id: string): () => boolean {
  const version = ++threadClock;
  threadVersions.set(id, version);
  return () => threadVersions.get(id) === version;
}

/** Bumps a thread's generation on direct writes (`putThread`, `dropThread`) so older in-flight polls cannot overwrite it. */
export function touchThread(id: string): void {
  threadVersions.set(id, ++threadClock);
}

/** Captures the clock before a list poll (`refreshThreads`, `refreshPolledThreads`) starts. */
export function beginThreadPoll(): number {
  return ++threadClock;
}

/** Filters a polled list to threads not superseded by a newer per-thread read/write, and advances their recorded version. */
export function acceptPolledThreads(list: readonly Thread[], startedAt: number): Thread[] {
  const fresh: Thread[] = [];
  for (const thread of list) {
    if ((threadVersions.get(thread.id) ?? 0) > startedAt) continue;
    threadVersions.set(thread.id, startedAt);
    fresh.push(thread);
  }
  return fresh;
}

/** Merges polled threads, keeping the objects whose content did not change, so their rows keep their props. */
export function reuseThreads(base: Record<string, Thread>, list: readonly Thread[]) {
  let next: Record<string, Thread> | null = null;
  for (const thread of list) {
    const known = (next ?? base)[thread.id];
    if (known !== undefined && sameData(known, thread)) continue;
    next ??= { ...base };
    next[thread.id] = thread;
  }
  return { changed: next !== null, threads: next ?? base };
}

