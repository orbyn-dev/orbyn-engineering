// @vitest-environment node
import { beforeEach, describe, expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import { MAX_RECENT_THREADS, resolveRecentThreads, useRecentThreads } from "./recentThreads";

const thread = (id: string, updated_at: string, archived = false): Thread => ({
  id,
  project_id: "p1",
  title: `Thread ${id}`,
  engine: "claude",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: updated_at,
  updated_at,
  ...(archived ? { lifecycle: { archived_at: "2026-01-02T00:00:00Z" } as Thread["lifecycle"] } : {}),
});

beforeEach(() => {
  useRecentThreads.getState().reset();
});

describe("useRecentThreads", () => {
  it("tracks MRU order, deduplicates revisits, and respects the max cap", () => {
    const store = useRecentThreads.getState();
    store.recordVisit("t1");
    store.recordVisit("t2");
    store.recordVisit("t3");
    expect(useRecentThreads.getState().ids).toEqual(["t3", "t2", "t1"]);

    store.recordVisit("t1");
    expect(useRecentThreads.getState().ids).toEqual(["t1", "t3", "t2"]);

    for (let i = 0; i < MAX_RECENT_THREADS + 5; i += 1) {
      useRecentThreads.getState().recordVisit(`extra-${i}`);
    }
    expect(useRecentThreads.getState().ids).toHaveLength(MAX_RECENT_THREADS);
    expect(useRecentThreads.getState().ids[0]).toBe(`extra-${MAX_RECENT_THREADS + 4}`);
  });

  it("resolves visited threads in MRU order, drops archived/missing ones, and appends unvisited by updated_at", () => {
    const map: Record<string, Thread> = {
      a: thread("a", "2026-01-01T01:00:00Z"),
      b: thread("b", "2026-01-01T02:00:00Z"),
      c: thread("c", "2026-01-01T03:00:00Z"),
      d: thread("d", "2026-01-01T04:00:00Z", true),
      e: thread("e", "2026-01-01T05:00:00Z"),
    };

    const resolved = resolveRecentThreads(["b", "missing", "d", "a"], map);
    expect(resolved.map((item) => item.id)).toEqual(["b", "a", "e", "c"]);
  });
});
