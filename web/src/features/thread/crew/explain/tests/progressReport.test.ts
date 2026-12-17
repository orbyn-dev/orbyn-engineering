import { describe, expect, it } from "vitest";
import type { WireThreadEvent } from "../../../../../api/types";
import type { SessionQuestion } from "../../../../../generated/SessionQuestion";
import type {
  ApprovalItem,
  DiffSummaryItem,
  NoticeItem,
  PlanItem,
  ThreadItem,
  ToolItem,
} from "../../../../../product/timeline/types";
import { progressReportOf } from "../progressReport";

const at = (minute: number, second = 0) => new Date(2026, 11, 16, 10, minute, second).toISOString();
const custom = (seq: number, name: string, value: unknown, ts = at(0)): WireThreadEvent => ({
  seq, thread_id: "w2", run_id: "r1", ts, event: { type: "CUSTOM", name, value: value as never },
} as WireThreadEvent);

const tool = (key: string, seq: number, minute: number, name: string, args: unknown, over: Partial<ToolItem> = {}): ToolItem => ({
  kind: "tool", key, callId: key, seq, ts: at(minute), runId: "r1", name,
  args: typeof args === "string" ? args : JSON.stringify(args),
  output: "", result: "ok", done: true, exitCode: null, ...over,
});

const plan = (key: string, seq: number, minute: number, steps: { text: string; status: string | null }[]): PlanItem => ({
  kind: "plan", key, seq, ts: at(minute), runId: "r1", steps,
});

const diff = (key: string, seq: number, minute: number, files: DiffSummaryItem["files"]): DiffSummaryItem => ({
  kind: "diff", key, seq, ts: at(minute), runId: "r1", files,
});

const approval = (key: string, seq: number, minute: number, over: Partial<ApprovalItem["approval"]> = {}): ApprovalItem => ({
  kind: "approval", key, seq, ts: at(minute), runId: "r1",
  approval: {
    id: "ap-1", thread_id: "w2", run_id: "r1", kind: "command", summary: "Run the approval fixture",
    detail: null, state: "pending", decided_by: null, decided_at: null, created_at: at(minute), via: null, ...over,
  },
});

const notice = (key: string, seq: number, minute: number, text: string): NoticeItem => ({
  kind: "notice", key, seq, ts: at(minute), runId: "r1", tone: "error", text, code: null,
});

const question = (over: Partial<SessionQuestion> = {}): SessionQuestion => ({
  id: "q-1", thread_id: "w2", worker_thread_id: "w2", task_id: "T1", state: "pending",
  asked_at: at(5), decided_at: null, answer_option_labels: [],
  prompts: [{ header: "Command approval", question: "Run the keyboard fixture?", options: ["Allow once", "Deny"], multi_select: false, allow_other: false, secret: false }],
  ...over,
});

describe("progress report since previous checkpoint", () => {
  it("reports no checkpoint honestly and never treats a failed or cancelled compaction as one", () => {
    const report = progressReportOf({
      items: [tool("t1", 2, 1, "Bash", { command: "npm test" })],
      evidenceEvents: [
        custom(1, "context.compacting", {}, at(0, 50)),
        custom(3, "context.compaction_failed", { message: "provider closed" }, at(1, 0)),
        custom(4, "context.compaction_stopped", { cancelled: true }, at(1, 10)),
      ],
      questions: [],
    });
    expect(report).toMatchObject({ hasCheckpoint: false, checkpoint: null, emptySince: false, timeSpan: null });
    expect(report.tools).toEqual({ total: 0, groups: [] });
    expect(report.plan.state).toBe("unknown");
  });

  it("derives tools, files, checks, blockers, worker plan changes and time span from the loaded records since the checkpoint", () => {
    const events: WireThreadEvent[] = [
      custom(2, "context.compacting", {}, at(0, 59)),
      custom(3, "context.compacted", { beforeTokens: 18100, afterTokens: 10420 }, at(1, 0)),
      custom(4, "context.injection", { instructions: { complete: false, omitted: ["docs/CLAUDE.md"] } }, at(1, 30)),
      custom(5, "context.compaction_failed", { message: "later compaction failed" }, at(6, 30)),
    ];
    const items: ThreadItem[] = [
      plan("plan:0", 1, 0, [{ text: "Read code", status: "completed" }, { text: "Add focus trap", status: "in_progress" }, { text: "Update handler", status: "pending" }]),
      tool("t1", 5, 2, "Bash", { command: "npm test -- keyboard" }, { result: "12 passed", exitCode: 0, outcome: "success" }),
      tool("t2", 6, 3, "Bash", { command: "cargo test -p orbyn-core approval" }, { result: "1 failed", exitCode: 1, outcome: "failure" }),
      tool("t3", 7, 4, "Bash", { command: "git status" }, { result: "clean", exitCode: 0, outcome: "success" }),
      tool("t4", 8, 4, "Grep", { pattern: "Escape" }, { result: "denied", outcome: "failure" }),
      tool("t5", 9, 5, "Edit", { file_path: "src/narrow.ts" }, { result: "ok", outcome: "success" }),
      tool("t6", 10, 5, "Read", { file_path: "README.md" }, { result: "…", outcome: "success" }),
      tool("t7", 11, 6, "apply_patch", "*** Begin Patch\n*** End Patch", { result: "ok", outcome: "success" }),
      tool("t8", 12, 6, "Bash", { command: "npx vitest run" }, { result: null, done: true }),
      diff("diff:1", 13, 7, [
        { path: "src/narrow.ts", additions: 18, deletions: 4 },
        { path: "docs/shared.md", additions: 22, deletions: 0 },
      ]),
      plan("plan:1", 14, 8, [{ text: "Read code", status: "completed" }, { text: "Add focus trap", status: "completed" }, { text: "Update handler", status: "in_progress" }, { text: "Document controls", status: "pending" }]),
      approval("ap:1", 15, 9),
      notice("n:1", 16, 10, "Run failed: provider closed"),
    ];
    const report = progressReportOf({
      items,
      evidenceEvents: events,
      questions: [question(), question({ id: "q-2", state: "answered", asked_at: at(2), decided_at: at(3) })],
    });
    expect(report).toMatchObject({
      hasCheckpoint: true,
      checkpoint: { clock: "10:01", tokens: "18,100 → 10,420 tokens" },
      emptySince: false,
      timeSpan: "10:01 → 10:10 · 9 min",
    });
    // Tools run: grouped counts by kind (edit includes apply_patch; pre-checkpoint records excluded).
    expect(report.tools.total).toBe(8);
    expect(report.tools.groups).toEqual([
      { kind: "command", label: "Commands", count: 4 },
      { kind: "read", label: "Reads", count: 1 },
      { kind: "edit", label: "Edits", count: 2 },
      { kind: "search", label: "Searches", count: 1 },
    ]);
    // Files changed: diff stats win over the edit call; deleted/unparseable never invent paths.
    expect(report.files.rows).toEqual([
      { path: "src/narrow.ts", detail: "+18 −4" },
      { path: "docs/shared.md", detail: "+22 −0" },
    ]);
    expect(report.files.unknown).toBe(false);
    expect(report.files.note).toBe("1 edit call carried no structured file path; those files stay Unknown.");
    // Checks: only check-like calls count as checks; the failed Grep is evidence, not a check result.
    expect(report.checks.rows.map((row) => [row.label, row.status, row.statusLabel, row.note])).toEqual([
      ["npm test -- keyboard", "passed", "Passed", null],
      ["cargo test -p orbyn-core approval", "failed", "Failed", null],
      ["npx vitest run", "unknown", "Unknown", "No result reported."],
    ]);
    expect(report.checks).toMatchObject({ passed: 1, failed: 1, unknown: 1 });
    expect(report.checks.failedCalls.map((call) => call.label)).toEqual(["Grep"]);
    expect(report.checks.rows.map((row) => row.clock)).toEqual(["10:02", "10:03", "10:06"]);
    // Blockers: pending approval/question, error notice, incomplete discovery, omitted path, failed compaction.
    expect(report.blockers.rows.map((row) => [row.kind, row.label])).toEqual([
      ["approval", "Approval pending · Run the approval fixture"],
      ["question", "Question pending · Command approval — Run the keyboard fixture?"],
      ["failure", "Error · Run failed: provider closed"],
      ["context", "Instruction discovery incomplete"],
      ["context", "Context omitted · docs/CLAUDE.md"],
      ["context", "Compaction failed; history remains readable"],
    ]);
    expect(report.blockers.unknowns).toEqual([]);
    expect(report.blockers.truncated).toBe(0);
    // Worker plan: added one to-do, changed two statuses; the bot-local summary is preserved.
    expect(report.plan.state).toBe("changes");
    expect(report.plan.summary).toBe("Added 1 · Changed 2");
    expect(report.plan.rows.map((row) => [row.kind, row.text, row.detail])).toEqual([
      ["changed", "Add focus trap", "in progress → complete"],
      ["changed", "Update handler", "pending → in progress"],
      ["added", "Document controls", "New worker to-do"],
    ]);
    expect(report.plan.currentSummary).toBe("2 complete · 1 in progress · 1 pending");
  });

  it("uses the latest committed checkpoint as the boundary and keeps only the records after it", () => {
    const events = [
      custom(3, "context.compacted", { beforeTokens: 9000, afterTokens: 4000 }, at(1, 0)),
      custom(5, "context.compacting", {}, at(4, 0)),
      custom(6, "context.compaction_failed", { cancelled: false }, at(4, 30)),
      custom(8, "context.compacted", { beforeTokens: 12000, afterTokens: 5000 }, at(5, 0)),
    ];
    const items: ThreadItem[] = [
      tool("before", 4, 2, "Bash", { command: "npm test" }, { exitCode: 0, outcome: "success" }),
      tool("after", 9, 6, "Bash", { command: "npm run lint" }, { exitCode: 0, outcome: "success" }),
    ];
    const report = progressReportOf({ items, evidenceEvents: events, questions: [] });
    expect(report.checkpoint).toMatchObject({ clock: "10:05", tokens: "12,000 → 5,000 tokens" });
    expect(report.timeSpan).toBe("10:05 → 10:06 · 1 min");
    expect(report.tools.total).toBe(1);
    expect(report.checks.rows.map((row) => row.label)).toEqual(["npm run lint"]);
    expect(report.blockers.rows).toEqual([]);
  });

  it("handles plan reorder, removal, recorded-without-baseline and unchanged plans honestly", () => {
    const baseEvents = [custom(1, "context.compacted", { beforeTokens: 100, afterTokens: 50 }, at(1, 0))];
    const before = plan("p:0", 1, 0, [{ text: "A", status: "completed" }, { text: "B", status: "pending" }]);
    const reordered = progressReportOf({
      items: [before, plan("p:1", 2, 2, [{ text: "B", status: "pending" }, { text: "A", status: "completed" }])],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(reordered.plan).toMatchObject({ state: "changes", summary: "Reordered", rows: [{ kind: "reordered" }] });

    const removed = progressReportOf({
      items: [before, plan("p:1", 2, 2, [{ text: "A", status: "completed" }])],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(removed.plan).toMatchObject({ state: "changes", summary: "Removed 1" });
    expect(removed.plan.rows).toEqual([{ key: "plan:del:B", kind: "removed", kindLabel: "Removed", text: "B", detail: "Removed from the worker plan" }]);

    const unchanged = progressReportOf({
      items: [before, plan("p:1", 2, 2, [{ text: "A", status: "completed" }, { text: "B", status: "pending" }])],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(unchanged.plan).toMatchObject({ state: "unchanged", summary: "No worker plan change since the previous checkpoint.", rows: [] });
    expect(unchanged.plan.currentSummary).toBe("1 complete · 1 pending");

    const recorded = progressReportOf({
      items: [plan("p:1", 2, 2, [{ text: "A", status: "in_progress" }])],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(recorded.plan).toMatchObject({ state: "recorded", summary: "Worker plan recorded after the checkpoint; no earlier snapshot to compare." });

    const afterOnlyNoUpdate = progressReportOf({
      items: [before],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(afterOnlyNoUpdate.plan).toMatchObject({ state: "unchanged", summary: "No worker plan update since the previous checkpoint." });
  });

  it("keeps files, questions and empty windows Unknown or honestly empty instead of fabricating data", () => {
    const baseEvents = [custom(1, "context.compacted", { beforeTokens: 100, afterTokens: 50 }, at(1, 0))];

    const noFileEvidence = progressReportOf({
      items: [tool("r", 2, 2, "Read", { file_path: "README.md" }, { outcome: "success" })],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(noFileEvidence.files).toMatchObject({ rows: [], unknown: true });
    expect(noFileEvidence.files.note).toContain("No file-change tool or diff event is recorded");
    expect(noFileEvidence.checks.rows).toEqual([]);
    expect(noFileEvidence.checks.failedCalls).toEqual([]);
    expect(noFileEvidence.blockers).toMatchObject({ rows: [], unknowns: [] });

    const unparsedOnly = progressReportOf({
      items: [tool("e", 2, 2, "apply_patch", "not json", { outcome: "success" })],
      evidenceEvents: baseEvents, questions: [],
    });
    expect(unparsedOnly.files).toMatchObject({ rows: [], unknown: true });
    expect(unparsedOnly.files.note).toBe("1 edit call carried no structured file path; those files stay Unknown.");

    const unknownQuestions = progressReportOf({
      items: [tool("x", 2, 2, "Read", { file_path: "a.ts" }, { outcome: "success" })],
      evidenceEvents: baseEvents, questions: null,
    });
    expect(unknownQuestions.blockers.unknowns).toEqual(["Pending questions: Unknown · the session view did not report question rows."]);

    const cancelled = progressReportOf({
      items: [],
      evidenceEvents: baseEvents,
      questions: [],
      cancelled: true,
    });
    expect(cancelled.blockers.rows.map((row) => row.label)).toEqual(["Run cancelled or interrupted"]);

    const emptySince = progressReportOf({ items: [], evidenceEvents: baseEvents, questions: [] });
    expect(emptySince).toMatchObject({ hasCheckpoint: true, emptySince: true, timeSpan: null });
    expect(emptySince.tools.total).toBe(0);
    expect(emptySince.plan.state).toBe("unknown");
  });
});
