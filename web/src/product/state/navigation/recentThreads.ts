import { create } from "zustand";
import type { Thread } from "../../../api/types";

export const MAX_RECENT_THREADS = 25;

interface RecentThreadsState {
  /** Thread IDs ordered most-recently-visited first. */
  ids: string[];
  /** Whether the Ctrl+Tab MRU switcher modal is currently open. */
  open: boolean;
  /** Direction the switcher was opened with: 1 for Ctrl+Tab, -1 for Ctrl+Shift+Tab. */
  direction: 1 | -1;
  recordVisit(threadId: string): void;
  remove(threadId: string): void;
  openSwitcher(direction?: 1 | -1): void;
  closeSwitcher(): void;
  reset(): void;
}

export const useRecentThreads = create<RecentThreadsState>((set) => ({
  ids: [],
  open: false,
  direction: 1,
  recordVisit: (threadId) =>
    set((state) => {
      if (!threadId) return state;
      if (state.ids[0] === threadId) return state;
      const next = [threadId, ...state.ids.filter((id) => id !== threadId)].slice(0, MAX_RECENT_THREADS);
      return { ids: next };
    }),
  remove: (threadId) =>
    set((state) => {
      if (!state.ids.includes(threadId)) return state;
      return { ids: state.ids.filter((id) => id !== threadId) };
    }),
  openSwitcher: (direction = 1) => set({ open: true, direction }),
  closeSwitcher: () => set({ open: false }),
  reset: () => set({ ids: [], open: false, direction: 1 }),
}));

/**
 * Resolves the MRU thread list against loaded workspace threads.
 * Visited non-archived threads appear first in exact MRU order; any remaining
 * non-archived threads follow sorted by most recent update.
 */
export function resolveRecentThreads(
  recentIds: readonly string[],
  threads: Record<string, Thread>,
  limit = MAX_RECENT_THREADS,
): Thread[] {
  const seen = new Set<string>();
  const out: Thread[] = [];
  for (const id of recentIds) {
    const thread = threads[id];
    if (!thread || thread.lifecycle?.archived_at || seen.has(id)) continue;
    seen.add(id);
    out.push(thread);
    if (out.length >= limit) return out;
  }
  const rest = Object.values(threads)
    .filter((thread) => !seen.has(thread.id) && !thread.lifecycle?.archived_at)
    .sort((a, b) => (b.updated_at || "").localeCompare(a.updated_at || ""));
  for (const thread of rest) {
    out.push(thread);
    if (out.length >= limit) break;
  }
  return out;
}
