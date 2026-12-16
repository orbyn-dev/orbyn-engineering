import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import type { Approval } from "../../../../../api/types";
import type { PlanItem, ThreadItem, ToolItem } from "../../../../../product/timeline/types";
import {
  compactionEntriesOf,
  contextEvidenceOf,
  groupedToolCalls,
  outlineOf,
  searchTranscript,
  timelineOf,
} from "../evidenceModel";

const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();

const custom = (seq: number, name: string, value: unknown, ts = at(10, 27)): WireThreadEvent => ({
  seq,
  thread_id: "w2",
  run_id: "r1",
  ts,
  event: { type: "CUSTOM", name, value: value as JsonValue },
} as WireThreadEvent);

const tool = (over: Partial<ToolItem> & Pick<ToolItem, "key" | "callId" | "name">): ToolItem => ({
  kind: "tool",
  seq: 1,
  ts: at(10, 0),
  runId: "r1",
  args: "{}",
  output: "",
  result: "ok",
  done: true,
  exitCode: null,
  ...over,
});

const msg = (key: string, role: string, text: string, seq: number, done = true): ThreadItem => ({
  kind: "message", key, seq, ts: at(10, 0), runId: "r1", role, text, done,
});

describe("explain evidence model", () => {
  it("reads context inclusion rows with truthful evidence levels and an opaque provider row", () => {
    const events = [
      custom(10, "context.injection", {
        schema: 1,
        worker: "w2",
        attempt: "r1",
        task: "T1",
        checkpoint: "r1:start",
        sources: [
          { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "root", version: "9f2c00000000000041be", bytes: 1200, evidence: "available", state: "available", included: true },
          { kind: "instruction", name: "CLAUDE.md", origin: "checkout", path: "docs/CLAUDE.md", scope: "docs", version: "1234567890abcdef", evidence: "unknown", state: "omitted", included: false, reason: "unreadable" },
          { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", bytes: 2000, evidence: "included_by_orbyn", included: true },
          { kind: "brief", origin: "crew", version: "7e0a00000000000092f1", bytes: 900, evidence: "included_by_orbyn" },
          { kind: "skills", origin: "skills_inventory", version: "0d3f0000000000008b64", count: 12, inventory_complete: true, evidence: "selected", required: ["orbyn-ui-design"] },
          { kind: "provider", origin: "claude", evidence: "unknown" },
        ],
        instructions: { complete: true, added: ["AGENTS.md"], changed: [], removed: [], omitted: ["docs/CLAUDE.md"] },
        after_compaction: true,
        context_sent: true,
        restore: {
          required_restored: ["instructions", "brief", "orbyn_context"],
          instruction_paths: ["AGENTS.md"],
          tool_calls_replayed: 0,
          skill_bodies_redelivered: 0,
          note: "Orbyn re-sent its own run context after a compaction.",
        },
        provider_confirmation: "unknown",
      }),
    ];
    const context = contextEvidenceOf(events);
    expect(context.hasInjection).toBe(true);
    expect(context.attempt).toBe("r1");
    expect(context.afterCompaction).toBe(true);
    expect(context.restoreNote).toContain("re-sent");
    expect(context.restoreRequired).toEqual(["instructions", "brief", "orbyn_context"]);
    expect(context.restoredInstructionPaths).toEqual(["AGENTS.md"]);
    expect(context.toolCallsReplayed).toBe(0);
    expect(context.skillBodiesRedelivered).toBe(0);
    expect(context.contextSent).toBe(true);
    expect(context.providerConfirmed).toBe("unknown");
    expect(context.rows.map((row) => [row.name, row.evidenceLabel, row.tone])).toEqual([
      ["AGENTS.md", "Available", "muted"],
      ["docs/CLAUDE.md", "Unknown", "muted"],
      ["Orbyn context", "Included by Orbyn", "info"],
      ["Attempt brief", "Included by Orbyn", "info"],
      ["Selected skills · 12", "Selected", "info"],
      ["Provider context", "Unknown", "muted"],
    ]);
    const agents = context.rows[0]!;
    expect(agents.origin).toBe("Workspace instructions · root");
    expect(agents.digest).toBe("sha256:9f2c0000…41be");
    expect(agents.detail).toContain("does not prove inclusion");
    expect(context.rows[1]!.detail).toContain("could not be read");
    expect(context.rows[1]!.detail).toContain("never shown as delivered");
    expect(context.rows[2]!.detail).toContain("no provider receipt");
    expect(context.rows[4]!.detail).toContain("required: orbyn-ui-design");
    expect(context.rows[5]!.detail).toContain("Context unavailable");
    expect(context.rows[5]!.detail).toContain("provider did not report context");
    expect(context.instructionChanges.added).toEqual(["AGENTS.md"]);
    expect(context.instructionChanges.omitted).toEqual(["docs/CLAUDE.md"]);
  });

  it("treats a missing injection record as context unavailable rather than guessed", () => {
    expect(contextEvidenceOf([])).toMatchObject({ hasInjection: false, rows: [], sourceCount: 0 });
    const partial = contextEvidenceOf([custom(5, "context.injection", {
      schema: 1,
      sources: [{ kind: "instruction", path: "AGENTS.md", evidence: "available" }],
      instructions: { complete: false },
    })]);
    expect(partial.instructionsComplete).toBe(false);
    expect(partial.rows).toHaveLength(1);
  });

  it("honours bare-run context, unsafe or malformed rows and the worker match guard", () => {
    const events = [
      // A malformed or future-schema record is ignored rather than guessed.
      custom(1, "context.injection", { schema: 2, sources: [{ kind: "instruction", path: "AGENTS.md", evidence: "available" }] }),
      custom(2, "context.injection", {
        schema: 1,
        worker: "w-other",
        attempt: "r-other",
        sources: [{ kind: "instruction", path: "other/AGENTS.md", evidence: "available" }],
        instructions: { complete: true },
      }),
      custom(3, "context.injection", {
        schema: 1,
        worker: "w2",
        attempt: "r1",
        sources: [
          { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "", version: "9f2c00000000000041be", evidence: "available", state: "available" },
          // Unsafe or absolute paths are dropped, never rendered.
          { kind: "instruction", path: "/etc/passwd", evidence: "available", state: "available" },
          { kind: "instruction", path: "../secret.md", evidence: "available", state: "available" },
          { kind: "instruction", name: "CLAUDE.md", origin: "checkout", path: "src/CLAUDE.md", scope: "src", evidence: "unknown", state: "omitted", reason: "budget" },
          { kind: "instruction", name: "weird.md", origin: "checkout", path: "weird.md", evidence: "unknown", state: "omitted", reason: "something-new" },
          { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", evidence: "selected", included: false },
          { kind: "provider", origin: "codex", evidence: "unknown" },
        ],
        instructions: { complete: false, added: [], changed: [], removed: [], omitted: ["src/CLAUDE.md"] },
        context_sent: false,
      }),
    ];
    const sameWorker = contextEvidenceOf(events, "w2");
    expect(sameWorker.hasInjection).toBe(true);
    expect(sameWorker.attempt).toBe("r1");
    expect(sameWorker.rows.map((row) => row.name)).toEqual(["AGENTS.md", "src/CLAUDE.md", "weird.md", "Orbyn context", "Provider context"]);
    expect(sameWorker.instructionsComplete).toBe(false);
    expect(sameWorker.contextSent).toBe(false);
    expect(sameWorker.rows[0]!.origin).toBe("Workspace instructions");
    expect(sameWorker.rows[1]!.detail).toContain("over budget");
    expect(sameWorker.rows[2]!.detail).toContain("Omitted from this attempt.");
    expect(sameWorker.rows[2]!.detail).not.toContain("something-new");
    expect(sameWorker.rows[3]!.detail).toContain("Run context not sent (bare run kind)");
    expect(sameWorker.rows[3]!.evidenceLabel).toBe("Selected");
    // Another worker's record is ignored when the selected worker is known.
    expect(contextEvidenceOf(events, "w3").hasInjection).toBe(false);
  });

  it("builds compaction checkpoints: committed, unavailable counts, cancelled and failed are never complete", () => {
    const events = [
      custom(1, "context.compacting", { trigger: "auto", compactionId: "c1" }, at(10, 27, 30)),
      custom(2, "context.compacted", { trigger: "auto", beforeTokens: 18100, afterTokens: 10420, coveredItems: 3, summary: "safe summary text" }, at(10, 27, 38)),
      custom(3, "context.compacting", { trigger: "auto" }, at(10, 40)),
      custom(4, "context.compacted", { beforeTokens: 5000 }, at(10, 41)),
      custom(5, "context.compaction_failed", { cancelled: true }, at(10, 45)),
      custom(6, "context.compacting", { trigger: "manual" }, at(10, 50)),
      custom(7, "context.compaction_failed", { message: "provider refused" }, at(10, 51)),
      custom(8, "context.compacting", { trigger: "auto" }, at(10, 55)),
    ];
    const entries = compactionEntriesOf(events);
    expect(entries.map((entry) => entry.status)).toEqual(["committed", "committed", "cancelled", "failed", "running"]);
    expect(entries[0]).toMatchObject({ beforeTokens: 18100, afterTokens: 10420, coveredItems: 3, summaryText: "safe summary text", clock: "10:27" });
    expect(entries[1]).toMatchObject({ beforeTokens: 5000, afterTokens: null, coveredItems: null, summaryText: null });
    expect(entries[3]!.status).toBe("failed");
    expect(entries[4]!.status).toBe("running");
  });

  it("groups tool calls with the operation fallback, excludes source rows from the count and keeps failures visible", () => {
    const items: ThreadItem[] = [
      tool({ key: "t:r1:1", callId: "1", name: "Read", args: JSON.stringify({ file_path: "src/settings.ts" }) }),
      tool({ key: "t:r1:2", callId: "2", name: "Grep", args: JSON.stringify({ pattern: "team.enabled", path: "src" }), result: "2 matches" }),
      tool({ key: "t:r1:3", callId: "3", name: "Grep", args: JSON.stringify({ pattern: "local choice", path: "src" }), result: "1 match" }),
      tool({ key: "t:r1:4", callId: "4", name: "Glob", args: JSON.stringify({ pattern: "src/**/*.ts" }), result: "14 files" }),
      tool({ key: "t:r1:5", callId: "5", name: "Bash", args: JSON.stringify({ command: "npm test" }), exitCode: 1, result: "failed" }),
      tool({ key: "t:r1:6", callId: "6", name: "Bash", args: JSON.stringify({ command: "rm -rf build" }), result: "Denied · approval required" }),
    ];
    const groups = groupedToolCalls(items, false, false);
    // 1 Read + 2 Greps + 1 Glob + 2 commands = 6 calls; the program/source row is not counted.
    expect(groups.reduce((sum, group) => sum + group.count, 0)).toBe(6);
    // Consecutive commands share the current operation grouping; failures and denials stay visible.
    expect(groups.map((group) => group.count)).toEqual([1, 3, 2]);
    expect(groups[0]).toMatchObject({ count: 1, kindLabel: "read" });
    expect(groups[1]!.heading).toContain("Searched the code 3 times");
    expect(groups[2]!.warning).toBe("1 failed · 1 denied");
    expect(groups[2]!.children[0]).toMatchObject({ state: "failed", stateLabel: "Failed" });
    expect(groups[2]!.children[1]).toMatchObject({ state: "denied", stateLabel: "Denied" });
    // A stopped call in a finished run stays visible too.
    const stopped = groupedToolCalls([tool({ key: "t:r1:7", callId: "7", name: "Bash", args: JSON.stringify({ command: "sleep 10" }), done: false, result: null })], false, false);
    expect(stopped[0]!.warning).toContain("1 stopped");
    expect(stopped[0]!.children[0]).toMatchObject({ state: "stopped" });
  });

  it("builds the outline from human messages only, preserving approval and failure markers", () => {
    const items: ThreadItem[] = [
      msg("msg:r1:q1", "user", "You are Crew bot for U2.\n\nTask:\nFocus the dialog when it opens.\n\nScope: src/settings/*", 1),
      tool({ key: "t:r1:1", callId: "1", name: "Grep", args: JSON.stringify({ pattern: "focus?" }), result: "focus trap added", seq: 2 }),
      msg("msg:r1:a1", "assistant", "Focus order audited; the dialog opens on the trigger.", 3, true),
      { kind: "approval", key: "ap:r1", seq: 4, ts: at(10, 30), runId: "r1", approval: { id: "ap1", kind: "command", summary: "Allow the keyboard fixture to run", state: "pending" } as unknown as Approval },
      tool({ key: "t:r1:2", callId: "2", name: "Bash", args: JSON.stringify({ command: "npm test" }), exitCode: 1, result: "failed", seq: 5 }),
      msg("msg:r1:q2", "user", "Why did the keyboard check fail?", 6),
      { kind: "notice", key: "notice:r1:7", seq: 7, ts: at(10, 31), runId: "r1", tone: "error", text: "Keyboard check failed · exit 1", code: "run_failed" },
    ];
    const outline = outlineOf(items);
    const questions = outline.filter((entry) => entry.kind === "question");
    expect(questions).toHaveLength(2);
    expect(questions[0]!.title).toContain("Focus the dialog when it opens.");
    expect(questions[0]!.marker).toBe("Answered");
    expect(questions[0]!.preview).toContain("Focus order audited");
    expect(questions[1]!.marker).toBe("Open");
    expect(questions[1]!.preview).toBeNull();
    // Tool output with a question mark, approvals and failures never become user questions.
    expect(questions.map((entry) => entry.title).join(" ")).not.toContain("focus trap added");
    expect(outline.find((entry) => entry.kind === "approval")).toMatchObject({ marker: "Approval", title: "Approval · Allow the keyboard fixture to run" });
    expect(outline.filter((entry) => entry.kind === "failure").map((entry) => entry.marker)).toEqual(["Failed", "Failed"]);
  });

  it("searches only loaded records, newest first, with attribution and message ids", () => {
    const items: ThreadItem[] = [
      msg("msg:r1:q1", "user", "Make the keyboard check pass.", 1),
      tool({ key: "t:r1:1", callId: "1", name: "Grep", args: JSON.stringify({ pattern: "keyboard check" }), result: "2 matches", seq: 2 }),
      msg("msg:r1:a1", "assistant", "The keyboard check passes after the dialog fix.", 3),
      { kind: "plan", key: "act:r1:p1", seq: 4, ts: at(10, 0), runId: "r1", steps: [{ text: "Run the keyboard check", status: "in_progress" }] } as PlanItem,
      { kind: "notice", key: "notice:r1:5", seq: 5, ts: at(10, 31), runId: "r1", tone: "error", text: "Keyboard check failed · exit 1", code: "run_failed" },
    ];
    const results = searchTranscript(items, "keyboard check", "U2 · Builder");
    expect(results.map((result) => result.kind)).toEqual(["Notice", "Plan", "Message", "Tool", "Message"]);
    expect(results[2]).toMatchObject({ kind: "Message", where: "U2 · Builder", messageId: "a1" });
    expect(results[2]!.snippet).toContain("keyboard check passes");
    expect(results[0]!.snippet).toContain("Keyboard check failed");
    expect(searchTranscript(items, "  ", "U2")).toEqual([]);
    expect(searchTranscript(items, "not present anywhere", "U2")).toEqual([]);
  });

  it("orders the timeline of context, checkpoints and evidence by event order", () => {
    const items: ThreadItem[] = [
      { kind: "plan", key: "act:r1:p1", seq: 2, ts: at(10, 5), runId: "r1", steps: [{ text: "a", status: null }, { text: "b", status: null }] } as PlanItem,
      tool({ key: "t:r1:1", callId: "9", name: "Bash", args: JSON.stringify({ command: "npm test" }), exitCode: 1, result: "fail", seq: 6, ts: at(10, 31) }),
    ];
    const events = [
      custom(1, "context.injection", { sources: [{}, {}, {}], instructions: { complete: true } }, at(10, 12)),
      custom(3, "context.compacting", {}, at(10, 27, 30)),
      custom(4, "context.compacted", { beforeTokens: 18100, afterTokens: 10420 }, at(10, 27, 38)),
      custom(5, "context.compaction_failed", { cancelled: true }, at(10, 30)),
    ];
    const rows = timelineOf(events, items);
    expect(rows.map((row) => row.label)).toEqual([
      "Context assembled",
      "Plan updated",
      "Compacting context",
      "Conversation compacted",
      "Compaction cancelled",
      "Failed call",
    ]);
    expect(rows[0]!.detail).toBe("3 sources");
    expect(rows[3]!.detail).toBe("18,100 → 10,420 tokens");
    expect(rows[5]!.tone).toBe("error");
    expect(rows.map((row) => row.clock)).toEqual(["10:12", "10:05", "10:27", "10:27", "10:30", "10:31"]);
  });
});
