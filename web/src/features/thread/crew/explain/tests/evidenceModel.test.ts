import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import type { Approval } from "../../../../../api/types";
import type { PlanItem, ThreadItem, ToolItem } from "../../../../../product/timeline/types";
import type { SessionContext } from "../../../../../generated/SessionContext";
import {
  compactionEntriesOf,
  contextEvidenceFromSession,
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

  it("keeps summarize-call usage on its own run when a later completion has no start", () => {
    const entries = compactionEntriesOf([
      custom(1, "context.compacting", { trigger: "manual" }),
      { ...custom(2, "context.compacted", { summarizationTokens: 0, summarizationCostUsd: 0 }), run_id: "r2" },
      custom(3, "context.compaction_failed", { message: "Interrupted" }),
    ]);
    expect(entries).toMatchObject([
      { key: "compact:1", status: "failed", trigger: "manual", summarizationTokens: null, summarizationCostUsd: null },
      { key: "compact:2", status: "committed", trigger: null, summarizationTokens: 0, summarizationCostUsd: 0 },
    ]);
  });

  it.each([{}, { compactionId: "b" }])("keeps an unnamed completion separate from ambiguous starts %j", (second) => {
    const entries = compactionEntriesOf([
      custom(1, "context.compacting", {}),
      custom(2, "context.compacting", second),
      custom(3, "context.compacted", { summarizationCostUsd: 0.03 }),
    ]);
    expect(entries).toMatchObject([
      { status: "running", summarizationCostUsd: null },
      { status: "running", summarizationCostUsd: null },
      { status: "committed", summarizationCostUsd: 0.03 },
    ]);
  });

  it("matches interleaved checkpoints by recorded id before applying costs or cancellation", () => {
    const entries = compactionEntriesOf([
      custom(1, "context.compacting", { compactionId: "a" }),
      custom(2, "context.compacting", { compactionId: "b" }),
      custom(3, "context.compacted", { compactionId: "a", summarizationTokens: { input: 100, cacheRead: 40 }, summarizationCostUsd: 0.02 }),
      custom(4, "context.compaction_stopped", { compactionId: "b" }),
    ]);
    expect(entries).toMatchObject([
      { key: "compact:1", status: "committed", summarizationTokens: 140, summarizationCostUsd: 0.02 },
      { key: "compact:2", status: "cancelled", summarizationTokens: null, summarizationCostUsd: null },
    ]);
  });

  it("reads provider compaction provenance, estimate flags, prune and summarize-call usage without deriving covered counts", () => {
    const events = [
      // OpenCode: summarize-call usage is its own shape; no covered/before/after counts.
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 7, 50)),
      custom(2, "context.compacted", {
        trigger: "manual", summary: "OpenCode summary", summarizationModel: "opencode/big-pickle",
        summarizationTokens: { input: 1200, output: 300, reasoning: 40, cacheRead: 800, cacheWrite: 100 }, summarizationCostUsd: 0.0123,
      }, at(10, 8, 5)),
      // Pi: derived item count, no covered tokens, no provider before/after guess.
      custom(3, "context.compacting", { trigger: "manual" }, at(10, 25, 50)),
      custom(4, "context.compacted", { trigger: "manual", beforeTokens: 1901, afterTokens: 1890, coveredItems: 8, coveredItemsSource: "derived", summary: "Pi note" }, at(10, 26, 5)),
      // DeepSeek summary row: exact items + estimated tokens + source; prune row: prune true, no before/after.
      custom(5, "context.compacting", { trigger: "auto" }, at(10, 47, 50)),
      custom(6, "context.compacted", { trigger: "auto", coveredItems: 9, coveredItemsSource: "deepseek-session-log", coveredTokens: 4210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", compactionId: "cmp-1" }, at(10, 48, 5)),
      custom(7, "context.compacting", { trigger: "auto" }, at(10, 49, 50)),
      custom(8, "context.compacted", { trigger: "auto", coveredItems: 1, coveredItemsSource: "deepseek-session-log", coveredTokens: 210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", prune: true }, at(10, 50, 5)),
      // A failed compaction paired with its start keeps the provider message; replay rows without provenance stay unreported.
      custom(9, "context.compacting", { trigger: "manual" }, at(10, 55, 50)),
      custom(10, "context.compaction_failed", { trigger: "manual", cancelled: false, message: "Nothing to compact (session too small)" }, at(10, 56)),
      custom(11, "context.compacted", { coveredItems: 3, coveredTokens: 8806, beforeTokens: 100, afterTokens: 50 }, at(10, 57)),
      custom(12, "context.compacted", {}, at(10, 58)),
    ];
    const entries = compactionEntriesOf(events);
    expect(entries.map((entry) => entry.status)).toEqual(["committed", "committed", "committed", "committed", "failed", "committed", "committed"]);
    const opencode = entries[0]!;
    expect(opencode).toMatchObject({
      trigger: "manual", beforeTokens: null, afterTokens: null, coveredItems: null, coveredItemsSource: null,
      coveredTokens: null, coveredTokensEstimated: false, coveredTokensSource: null, prune: false,
      summarizationTokens: 2440, summarizationCostUsd: 0.0123, summarizationModel: "opencode/big-pickle", summaryText: "OpenCode summary",
    });
    const pi = entries[1]!;
    expect(pi).toMatchObject({ trigger: "manual", beforeTokens: 1901, afterTokens: 1890, coveredItems: 8, coveredItemsSource: "derived", coveredTokens: null, summarizationTokens: null });
    const deepseek = entries[2]!;
    expect(deepseek).toMatchObject({ trigger: "auto", coveredItems: 9, coveredItemsSource: "deepseek-session-log", coveredTokens: 4210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", prune: false, summarizationTokens: null });
    expect(entries[3]).toMatchObject({ status: "committed", coveredItems: 1, coveredTokens: 210, coveredTokensEstimated: true, prune: true });
    expect(entries[4]).toMatchObject({ status: "failed", trigger: "manual", message: "Nothing to compact (session too small)" });
    expect(entries[5]).toMatchObject({ beforeTokens: 100, afterTokens: 50, coveredItems: 3, coveredItemsSource: null, coveredTokens: 8806, coveredTokensEstimated: false, coveredTokensSource: null });
    expect(entries[6]).toMatchObject({ trigger: null, coveredItems: null, coveredTokens: null, summarizationTokens: null, summarizationCostUsd: null, summarizationModel: null, prune: false, message: null });
    // Derived zero is preserved as 0, never null or dropped.
    const zero = compactionEntriesOf([custom(20, "context.compacted", { coveredItems: 0, coveredItemsSource: "derived" }, at(11, 0))])[0]!;
    expect(zero.coveredItems).toBe(0);
    expect(zero.coveredItemsSource).toBe("derived");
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

  it("maps the session view's service-attested context record to evidence rows without bodies", () => {
    const session = {
      at: at(10, 27), schema: 1, attempt_id: "run-1", engine: "claude", context_sent: true, after_compaction: true,
      instructions_state: null, instructions_complete: false,
      omitted: ["docs/CLAUDE.md"],
      required_restored: ["instructions", "brief", "orbyn_context"],
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "included_by_orbyn", version: "9f2c00000000000041be", bytes: 1200, included: true, unchanged: true, required: [] },
        { kind: "instruction", name: "CLAUDE.md", origin: "checkout", evidence: "unknown", version: "1234567890abcdef", bytes: 900, included: false },
        { kind: "instruction", name: "../secret.md", origin: "checkout", evidence: "available" },
        { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", version: "c14d0000000000005a78", bytes: 2000, included: true },
        { kind: "brief", name: "attempt_brief", origin: "crew", evidence: "included_by_orbyn", version: "7e0a00000000000092f1", bytes: 900, included: true },
        { kind: "skills", name: "selected_skills", origin: "skills_inventory", evidence: "selected", version: "0d3f0000000000008b64", count: 12, required: ["orbyn-ui-design"] },
        { kind: "provider", name: "provider_context", origin: "claude", evidence: "unknown" },
        { kind: "future_kind", name: "future_source", origin: "orbyn", evidence: "unknown", note: "future note" },
      ],
    } as unknown as SessionContext;
    const context = contextEvidenceFromSession(session);
    expect(context).toMatchObject({
      hasInjection: true, source: "session", enriched: false, attempt: "run-1", engine: "claude", at: at(10, 27), schema: 1,
      instructionsComplete: false, instructionsState: "partial", omitted: ["docs/CLAUDE.md"],
      restoreRequired: ["instructions", "brief", "orbyn_context"], afterCompaction: true, contextSent: true,
      sourceCount: 7, toolCallsReplayed: null, providerConfirmed: "unknown",
    });
    expect(context.rows.map((row) => [row.name, row.evidenceLabel, row.bytes, row.count])).toEqual([
      ["AGENTS.md", "Included by Orbyn", 1200, null],
      ["CLAUDE.md", "Unknown", 900, null],
      ["Orbyn context", "Included by Orbyn", 2000, null],
      ["Attempt brief", "Included by Orbyn", 900, null],
      ["Selected skills · 12", "Selected", null, 12],
      ["Provider context", "Unknown", null, null],
      ["future_source", "Unknown", null, null],
    ]);
    const agents = context.rows[0]!;
    expect(agents).toMatchObject({ kind: "instruction", unchanged: true, omitted: false, included: true, digest: "sha256:9f2c0000…41be" });
    expect(agents.detail).toContain("Included by Orbyn at assembly");
    expect(agents.detail).toContain("Recorded delivery does not prove the model used or followed it");
    const omittedRow = context.rows[1]!;
    expect(omittedRow).toMatchObject({ omitted: true, included: false });
    expect(omittedRow.detail).toContain("Omitted from this attempt");
    expect(omittedRow.detail).toContain("never shown as delivered");
    expect(context.rows[2]!.origin).toBe("Orbyn run context");
    expect(context.rows[2]!.detail).toContain("context body is not retained");
    expect(context.rows[4]!.origin).toBe("Skill inventory");
    expect(context.rows[4]!.required).toEqual(["orbyn-ui-design"]);
    expect(context.rows[4]!.detail).toContain("required: orbyn-ui-design");
    expect(context.rows[5]!.detail).toContain("Context unavailable ·");
    expect(context.rows[5]!.detail).toContain("no delivery receipt");
    expect(context.rows[6]!.kind).toBe("future_kind");
    expect(context.rows[6]!.detail).toContain("future note");
    // The unsafe instruction name is dropped, never repaired.
    expect(context.rows.some((row) => row.name.includes("secret"))).toBe(false);
  });

  it("enriches a session record from raw events of the same attempt only, and never guesses across attempts", () => {
    const session = {
      at: at(10, 27), schema: 1, attempt_id: "run-1", engine: "claude", context_sent: true, after_compaction: true,
      instructions_complete: false, omitted: ["docs/CLAUDE.md"], required_restored: ["instructions", "brief"],
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", version: "9f2c00000000000041be", bytes: 1200, included: true },
        { kind: "instruction", name: "CLAUDE.md", origin: "checkout", evidence: "unknown", bytes: 900, included: false },
        { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "selected", version: "c14d0000000000005a78", bytes: 2000, included: false },
        { kind: "skills", name: "selected_skills", origin: "skills_inventory", evidence: "selected", count: 4 },
      ],
    } as unknown as SessionContext;
    const raw = contextEvidenceOf([custom(10, "context.injection", {
      schema: 1, worker: "w2", attempt: "run-1", task: "T1", checkpoint: "run-1:start", engine: "claude",
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "root", version: "9f2c00000000000041be", bytes: 1200, evidence: "available", state: "available", included: true },
        { kind: "instruction", name: "CLAUDE.md", origin: "checkout", path: "docs/CLAUDE.md", scope: "docs", version: "1234567890abcdef", bytes: 900, evidence: "unknown", state: "omitted", included: false, reason: "unreadable" },
        { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", bytes: 2000, evidence: "selected", included: false, note: "This run kind reaches the engine bare (for example /compact); the run context was assembled but not sent." },
        { kind: "skills", origin: "skills_inventory", version: "0d3f0000000000008b64", count: 4, inventory_complete: false, evidence: "selected", required: ["orbyn-ui-design"] },
      ],
      instructions: { complete: false, added: [], changed: ["AGENTS.md"], removed: [], omitted: ["docs/CLAUDE.md"] },
      after_compaction: true,
      context_sent: true,
      restore: { required_restored: ["instructions", "brief"], instruction_paths: ["AGENTS.md"], tool_calls_replayed: 0, skill_bodies_redelivered: 0, note: "Orbyn re-sent its own run context after a compaction." },
    }, at(10, 27))]);
    const same = contextEvidenceFromSession(session, raw);
    expect(same).toMatchObject({ enriched: true, task: "T1", checkpoint: "run-1:start", toolCallsReplayed: 0, skillBodiesRedelivered: 0 });
    expect(same.restoreNote).toContain("re-sent");
    expect(same.restoredInstructionPaths).toEqual(["AGENTS.md"]);
    expect(same.instructionChanges.changed).toEqual(["AGENTS.md"]);
    // Enriched rows carry the raw record's full relative path, scope and omission reason.
    expect(same.rows[0]).toMatchObject({ name: "AGENTS.md", origin: "Workspace instructions · root", omitted: false });
    expect(same.rows[1]).toMatchObject({ name: "docs/CLAUDE.md", origin: "Workspace instructions · docs", omitted: true });
    expect(same.rows[1]!.detail).toContain("could not be read");
    expect(same.rows[2]!.note).toContain("bare");
    expect(same.rows[3]!.detail).toContain("inventory incomplete");
    expect(same.rows[3]!.required).toEqual(["orbyn-ui-design"]);

    const otherRaw = contextEvidenceOf([custom(11, "context.injection", {
      schema: 1, worker: "w2", attempt: "run-2",
      sources: [{ kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "OTHER/AGENTS.md", evidence: "available", state: "available" }],
      instructions: { complete: true, omitted: [] },
    })]);
    const different = contextEvidenceFromSession(session, otherRaw);
    expect(different).toMatchObject({ enriched: false, toolCallsReplayed: null, task: null });
    expect(different.rows[0]!.name).toBe("AGENTS.md");
    expect(different.rows[1]!.name).toBe("CLAUDE.md");
    expect(different.rows[1]!.detail).not.toContain("could not be read");
  });

  it("keeps an unavailable instruction discovery state and drops unsafe omitted paths", () => {
    const session = {
      at: at(10, 27), schema: 1, context_sent: false, after_compaction: false,
      instructions_state: "unavailable", instructions_complete: false,
      omitted: ["/etc/passwd", "../secret.md", "docs/CLAUDE.md"],
      sources: [{ kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "selected", included: false }],
    } as unknown as SessionContext;
    const context = contextEvidenceFromSession(session);
    expect(context.instructionsState).toBe("unavailable");
    expect(context.omitted).toEqual(["docs/CLAUDE.md"]);
    expect(context.contextSent).toBe(false);
    expect(context.rows[0]!.detail).toContain("assembled but not sent");
    expect(context.rows[0]!.detail).not.toContain("Assembled into the request");
  });

  it("pairs same-named instruction rows by source order only when both sides agree, and never guesses", () => {
    const session = {
      at: at(10, 27), schema: 1, attempt_id: "run-1", context_sent: true, after_compaction: false,
      instructions_complete: true, omitted: [],
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", version: "9f2c00000000000041be", bytes: 1200 },
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", version: "4b81000000000000cd2f", bytes: 800 },
      ],
    } as unknown as SessionContext;
    const raw = contextEvidenceOf([custom(10, "context.injection", {
      schema: 1, worker: "w2", attempt: "run-1",
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "", version: "9f2c00000000000041be", bytes: 1200, evidence: "available", state: "available" },
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "web/AGENTS.md", scope: "web", version: "4b81000000000000cd2f", bytes: 800, evidence: "available", state: "available" },
      ],
      instructions: { complete: true, omitted: [] },
    })]);
    const enriched = contextEvidenceFromSession(session, raw);
    expect(enriched.rows.map((row) => [row.name, row.origin, row.bytes])).toEqual([
      ["AGENTS.md", "Workspace instructions", 1200],
      ["web/AGENTS.md", "Workspace instructions · web", 800],
    ]);
    // If the raw record has a different number of same-named rows, neither is paired or guessed.
    const partialRaw = contextEvidenceOf([custom(11, "context.injection", {
      schema: 1, worker: "w2", attempt: "run-1",
      sources: [{ kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "web/AGENTS.md", scope: "web", version: "4b81000000000000cd2f", bytes: 800, evidence: "available", state: "available" }],
      instructions: { complete: true, omitted: [] },
    })]);
    const unmatched = contextEvidenceFromSession(session, partialRaw);
    expect(unmatched.rows.map((row) => row.name)).toEqual(["AGENTS.md", "AGENTS.md"]);
    expect(unmatched.rows.map((row) => row.origin)).toEqual(["Workspace instructions", "Workspace instructions"]);
  });
});
