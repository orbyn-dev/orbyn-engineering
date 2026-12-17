import { describe, expect, it } from "vitest";
import type { FileDiff } from "../../../../../generated/FileDiff";
import type { SessionDeliverable } from "../../../../../generated/SessionDeliverable";
import {
  DELIVERABLE_GUARANTEE,
  changedFileRowsOf,
  changedFileThreads,
  deliverableCountSummary,
  deliverableOutlineOf,
  deliverableRowOf,
  presentableScopePaths,
} from "../deliverablesModel";

const at = (hour: number, minute: number) => new Date(2026, 11, 16, hour, minute).toISOString();
const sha = (char: string) => char.repeat(64);

const deliverable = (over: Partial<SessionDeliverable> = {}): SessionDeliverable => ({
  path: "src/features/settings/controls/keyboard.ts",
  task_id: "T1",
  attempt_id: "a2",
  producing_bot_id: "U2",
  producing_bot_name: "U2 · Builder",
  revision: "e421c7abcdef0123456789",
  digest: sha("a"),
  size: 1840 as unknown as bigint,
  state: "verified",
  evidence: "keyboard check",
  selected_by: "person",
  selected_at: at(10, 41),
  last_seen_at: null,
  ...over,
});

describe("deliverable model", () => {
  it("maps verified, presented, changed, missing and moved with honest copy and no invented states", () => {
    const verified = deliverableRowOf(deliverable(), 0)!;
    expect(verified).toMatchObject({
      state: "verified", stateLabel: "Verified", tone: "good", botName: "U2 · Builder", botRole: "builder",
      revisionShort: "e421c7a", digestShort: "sha256:aaaaaaaa…aaaa", size: 1840,
      selectedByLabel: "Selected by person", selectedAtClock: "10:41",
    });
    expect(verified.detail).toBe("Verified by keyboard check for revision e421c7a.");
    expect(verified.key).toContain("keyboard.ts");

    const presented = deliverableRowOf(deliverable({ state: "presented", evidence: null }), 1)!;
    expect(presented).toMatchObject({ stateLabel: "Presented", tone: "info", evidence: null });
    expect(presented.detail).toBe("Digest matches at presentation; no positive verification for this revision yet.");

    const changed = deliverableRowOf(deliverable({
      state: "changed", evidence: null, current_digest: sha("c"), current_size: 1010 as unknown as bigint,
    }), 2)!;
    expect(changed).toMatchObject({ stateLabel: "Changed", tone: "wait" });
    expect(changed.detail).toContain("Changed since presentation · current sha256:cccccccc…cccc · 1,010 bytes");
    expect(changed.detail).toContain("stays until a new verified pass");

    const missing = deliverableRowOf(deliverable({ state: "missing", evidence: null, last_seen_at: at(10, 37) }), 3)!;
    expect(missing).toMatchObject({ stateLabel: "Missing", tone: "bad", lastSeenClock: "10:37" });
    expect(missing.detail).toBe("Missing · last seen 10:37. The presented path no longer holds the file.");

    const moved = deliverableRowOf(deliverable({
      state: "moved", evidence: null, moved_to: "docs/guides/keyboard.md", last_seen_at: at(10, 39),
    }), 4)!;
    expect(moved).toMatchObject({ stateLabel: "Moved", tone: "wait", movedTo: "docs/guides/keyboard.md" });
    expect(moved.detail).toBe("Moved to docs/guides/keyboard.md · last seen 10:39. The digest matches the new path.");
    const movedUnknown = deliverableRowOf(deliverable({ state: "moved", evidence: null, moved_to: null }), 5)!;
    expect(movedUnknown.detail).toContain("destination not reported");

    const unknown = deliverableRowOf(deliverable({ state: "future_state" }), 6)!;
    expect(unknown).toMatchObject({ state: "unknown", stateLabel: "State not reported", tone: "muted" });
    expect(unknown.detail).toBe("State not reported; no claim is made about this file.");
    // Evidence is only ever surfaced for a verified state.
    expect(unknown.evidence).toBeNull();
  });

  it("keeps selection provenance, chief-presented rows, inferred bot roles and safe digests", () => {
    const chief = deliverableRowOf(deliverable({
      producing_bot_id: "chief", producing_bot_name: "Chief of Staff", selected_by: "chief", evidence: null, state: "presented",
    }), 0)!;
    expect(chief).toMatchObject({ botRole: "architect", selectedByLabel: "Presented by Chief" });
    expect(deliverableRowOf(deliverable({ producing_bot_id: "design", producing_bot_name: "U1 · Designer" }), 0)!.botRole).toBe("designer");
    expect(deliverableRowOf(deliverable({ producing_bot_id: "qa", producing_bot_name: "Tester" }), 0)!.botRole).toBe("tester");
    expect(deliverableRowOf(deliverable({ selected_by: "agent" }), 0)!.selectedByLabel).toBe("Selected by agent");

    const odd = deliverableRowOf(deliverable({
      digest: "shortdigest", size: 0 as unknown as bigint, revision: "", producing_bot_name: null, evidence: null,
    }), 0)!;
    expect(odd).toMatchObject({ digestShort: "sha256:shortdigest", size: 0, revisionShort: "", botName: "U2" });
    expect(odd.detail).toContain("no evidence label was recorded");
  });

  it("drops deliverables without a safe relative path and never invents a moved destination", () => {
    expect(deliverableRowOf(deliverable({ path: "/etc/passwd" }), 0)).toBeNull();
    expect(deliverableRowOf(deliverable({ path: "../secret.md" }), 0)).toBeNull();
    expect(deliverableRowOf(deliverable({ path: "bad\u0000path" }), 0)).toBeNull();
    const movedUnsafe = deliverableRowOf(deliverable({ state: "moved", evidence: null, moved_to: "../elsewhere" }), 0)!;
    expect(movedUnsafe.movedTo).toBeNull();
    expect(movedUnsafe.detail).toContain("destination not reported");
  });

  it("counts states, distinguishes unknown from empty, and keeps the guarantee scoped to selected files", () => {
    const outline = deliverableOutlineOf([
      deliverable({ path: "a.ts" }),
      deliverable({ path: "b.ts", state: "presented", evidence: null }),
      deliverable({ path: "c.ts", state: "changed", evidence: null }),
      deliverable({ path: "d.ts", state: "missing", evidence: null }),
      deliverable({ path: "e.ts", state: "moved", evidence: null, moved_to: "f.ts" }),
      deliverable({ path: "g.ts", state: "future_state" }),
      deliverable({ path: "/bad" }),
    ]);
    expect(outline).toMatchObject({ known: true, verified: 1, presented: 1, changed: 1, missing: 1, moved: 1 });
    expect(outline.rows.map((row) => row.path)).toEqual(["a.ts", "b.ts", "c.ts", "d.ts", "e.ts", "g.ts"]);
    expect(deliverableCountSummary(outline)).toBe("6 · 1 verified · 1 presented · 1 changed · 1 missing · 1 moved");
    expect(deliverableOutlineOf([])).toMatchObject({ known: true, rows: [] });
    expect(deliverableCountSummary(deliverableOutlineOf([]))).toBe("0");
    expect(deliverableOutlineOf(undefined)).toMatchObject({ known: false, rows: [] });
    expect(deliverableOutlineOf(null)).toMatchObject({ known: false, rows: [] });
    expect(deliverableCountSummary(deliverableOutlineOf(undefined))).toBe("");
    expect(DELIVERABLE_GUARANTEE).toContain("names the bot that produced it and the revision it was checked against");
    expect(DELIVERABLE_GUARANTEE).toContain("never implies every intermediate log, scratch file or attempt is complete");
    expect(DELIVERABLE_GUARANTEE).toContain("Intermediate logs stay in Activity");
  });
});

describe("task changed files for presenting", () => {
  const diff = (over: Partial<FileDiff> & Pick<FileDiff, "path">): FileDiff => ({
    status: "modified", additions: 1, deletions: 0, patch: "", ...over,
  });

  it("lists observed non-deleted files sorted and drops unsafe paths", () => {
    const rows = changedFileRowsOf([
      diff({ path: "src/b.ts", status: "added", additions: 5 }),
      diff({ path: "src/a.ts", status: "modified", additions: 12, deletions: 3 }),
      diff({ path: "src/gone.ts", status: "deleted", deletions: 9 }),
      diff({ path: "../escape.ts", status: "added" }),
      diff({ path: "/abs.ts", status: "added" }),
      diff({ path: "src/a.ts", status: "modified", additions: 99 }),
      diff({ path: "docs/new.md", status: "untracked" }),
      diff({ path: "src/odd.ts", status: "typechange" }),
    ]);
    expect(rows.map((row) => [row.path, row.statusLabel, row.additions, row.deletions])).toEqual([
      ["docs/new.md", "New", 1, 0],
      ["src/a.ts", "Modified", 12, 3],
      ["src/b.ts", "Added", 5, 0],
      ["src/odd.ts", "Type changed", 1, 0],
    ]);
  });

  it("offers only concrete write-scope paths — globs are patterns, not presentable files", () => {
    expect(presentableScopePaths(["src/scope.ts", "src/glob/**", "docs/*.md", "a/[id].ts", "src/scope.ts", "../bad", "/abs", "src/real/file.ts"]))
      .toEqual(["src/scope.ts", "src/real/file.ts"]);
    expect(presentableScopePaths(null)).toEqual([]);
    expect(presentableScopePaths(undefined)).toEqual([]);
  });

  it("derives worker threads for the diff read, latest first, deduped and bounded", () => {
    expect(changedFileThreads({ attempts: [] })).toEqual([]);
    expect(changedFileThreads({ attempts: [{ worker_thread_id: null }, { worker_thread_id: "  " }] })).toEqual([]);
    expect(changedFileThreads({
      attempts: [
        { worker_thread_id: "w1" },
        { worker_thread_id: "w2" },
        { worker_thread_id: "w2" },
        { worker_thread_id: null },
        { worker_thread_id: "w3" },
        { worker_thread_id: "w4" },
      ],
    })).toEqual(["w4", "w3", "w2"]);
  });
});
