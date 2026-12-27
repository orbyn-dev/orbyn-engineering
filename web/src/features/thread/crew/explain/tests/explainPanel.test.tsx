import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import type { SessionContext } from "../../../../../generated/SessionContext";
import type { SessionQuestion } from "../../../../../generated/SessionQuestion";
import type { ThreadItem } from "../../../../../product/timeline/types";
import { ExplainPanel } from "../ExplainPanel";

const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();
const custom = (seq: number, name: string, value: unknown, ts = at(10, 27)): WireThreadEvent => ({
  seq, thread_id: "w2", run_id: "r1", ts, event: { type: "CUSTOM", name, value: value as JsonValue },
} as WireThreadEvent);

const items: ThreadItem[] = [
  { kind: "message", key: "msg:r1:q1", seq: 1, ts: at(10, 5), runId: "r1", role: "user", text: "You are Crew bot.\n\nTask:\nFocus the dialog on open.", done: true },
  { kind: "message", key: "msg:r1:a1", seq: 2, ts: at(10, 6), runId: "r1", role: "assistant", text: "Focus order audited; the dialog opens on the trigger.", done: true },
  { kind: "tool", key: "t:r1:1", callId: "1", seq: 3, ts: at(10, 7), runId: "r1", name: "Grep", args: JSON.stringify({ pattern: "focus" }), output: "", result: "1 match", done: true, exitCode: null },
];

const evidence: WireThreadEvent[] = [
  custom(10, "context.injection", {
    schema: 1,
    worker: "w2",
    attempt: "r1",
    sources: [
      { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "root", version: "9f2c00000000000041be", evidence: "available", state: "available" },
      { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", evidence: "included_by_orbyn", included: true },
      { kind: "provider", origin: "claude", evidence: "unknown" },
    ],
    instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
  }, at(10, 12)),
  custom(11, "context.compacting", { trigger: "auto" }, at(10, 27, 30)),
  custom(12, "context.compacted", { trigger: "auto", beforeTokens: 18100, afterTokens: 10420 }, at(10, 27, 38)),
];

function setup(over: Partial<{ items: ThreadItem[]; evidenceEvents: WireThreadEvent[]; live: boolean; trusted: boolean; sessionContext: SessionContext | null; questions: SessionQuestion[] | null }> = {}) {
  return render(
    <ExplainPanel
      botName="U2 · Builder"
      items={over.items ?? items}
      evidenceEvents={over.evidenceEvents ?? evidence}
      entries={[]}
      live={over.live ?? false}
      cancelled={false}
      trusted={over.trusted ?? true}
      workerThreadId="w2"
      sessionContext={over.sessionContext ?? null}
      questions={over.questions ?? null}
    />,
  );
}

describe("ExplainPanel", () => {
  it("starts collapsed and explains context inclusion with evidence levels", async () => {
    const user = userEvent.setup();
    setup();
    const toggle = screen.getByRole("button", { name: /Explain execution/ });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("tablist")).toBeNull();
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const panel = screen.getByRole("tabpanel", { name: "Context" });
    expect(within(panel).getByText("AGENTS.md")).toBeInTheDocument();
    expect(within(panel).getByText("sha256:9f2c0000…41be")).toBeInTheDocument();
    expect(within(panel).getAllByText("Available").length).toBeGreaterThan(0);
    expect(within(panel).getAllByText("Included by Orbyn").length).toBeGreaterThan(0);
    expect(within(panel).getByText(/Context unavailable · provider did not report context/)).toBeInTheDocument();
    expect(within(panel).getAllByText(/Recorded delivery does not prove the model used or followed it/).length).toBeGreaterThan(0);
    expect(within(panel).getByText(/Confirmed by provider/)).toBeInTheDocument();
  });

  it("collapses unchanged sources, shows bare-run context and restores, and hides context for an untrusted thread", async () => {
    const user = userEvent.setup();
    const events = [
      custom(10, "context.injection", {
        schema: 1,
        worker: "w2",
        attempt: "r1",
        sources: [
          { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "", version: "9f2c00000000000041be", evidence: "available", state: "available" },
          { kind: "instruction", name: "src/AGENTS.md", origin: "checkout", path: "src/AGENTS.md", scope: "src", version: "1234567890abcdef", evidence: "unavailable", state: "available", unchanged: true },
          { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", evidence: "selected", included: false },
        ],
        instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
        context_sent: false,
        after_compaction: true,
        restore: { required_restored: ["instructions", "brief"], instruction_paths: ["AGENTS.md"], tool_calls_replayed: 0, skill_bodies_redelivered: 0 },
      }, at(10, 12)),
    ];
    const { unmount } = setup({ evidenceEvents: events });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    const panel = screen.getByRole("tabpanel", { name: "Context" });
    expect(within(panel).getByText("AGENTS.md")).toBeInTheDocument();
    expect(within(panel).queryByText("src/AGENTS.md")).toBeNull();
    await user.click(within(panel).getByRole("button", { name: "Show 1 unchanged source" }));
    expect(within(panel).getByText("src/AGENTS.md")).toBeInTheDocument();
    expect(within(panel).getAllByText(/Context not sent for this run/).length).toBeGreaterThan(0);
    expect(within(panel).getByText(/Required restored: instructions, brief/)).toBeInTheDocument();
    expect(within(panel).getByText(/0 tool calls replayed/)).toBeInTheDocument();
    unmount();
    // Untrusted/imported threads hide context evidence instead of rendering it.
    setup({ evidenceEvents: events, trusted: false });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    expect(screen.getByText(/Hidden for untrusted, imported, or removed-project threads/)).toBeInTheDocument();
    expect(screen.queryByText("AGENTS.md")).toBeNull();
  });

  it("shows committed compaction checkpoints and marks unreported affected history items honestly", async () => {
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Compaction" }));
    const panel = screen.getByRole("tabpanel", { name: "Compaction" });
    expect(within(panel).getByText("Conversation compacted · 18,100 → 10,420 tokens")).toBeInTheDocument();
    // R2: no covered count in the event — providers do not supply one, so say so and never show a count.
    expect(within(panel).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(panel).queryByText("Affected history items")).toBeNull();
    expect(within(panel).getByText("Unavailable · the event carries no safe preview")).toBeInTheDocument();
    expect(within(panel).queryByText(/3 history items/)).toBeNull();
  });

  it("shows affected history items only when the loaded record carries a count, and never invents one", async () => {
    const user = userEvent.setup();
    setup({
      items: [],
      evidenceEvents: [
        custom(1, "context.compacting", {}, at(10, 0)),
        custom(2, "context.compacted", { beforeTokens: 900, afterTokens: 400, coveredItems: 3, summary: "safe summary text" }, at(10, 1)),
      ],
      questions: [],
    });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Compaction" }));
    const panel = screen.getByRole("tabpanel", { name: "Compaction" });
    expect(within(panel).getByText("Affected history items")).toBeInTheDocument();
    expect(within(panel).getByText("3 history items")).toBeInTheDocument();
    expect(within(panel).queryByText("Affected history items: Not reported by this provider.")).toBeNull();
  });

  it("shows a cancelled compaction as never complete and a missing record as unavailable", async () => {
    const user = userEvent.setup();
    setup({ evidenceEvents: [custom(1, "context.compacting", {}, at(10, 50)), custom(2, "context.compaction_failed", { cancelled: true }, at(10, 51))] });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Compaction" }));
    expect(screen.getByText("Compaction cancelled")).toBeInTheDocument();
    expect(screen.getByText("Stopped before commit. History is unchanged.")).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Context" }));
    expect(screen.getAllByText(/Context unavailable\./).length).toBeGreaterThan(0);
    expect(screen.getByText(/No context record for this worker yet/)).toBeInTheDocument();
  });

  it("groups tool calls, shows the outline and the event timeline, and searches only loaded records", async () => {
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Tool calls" }));
    expect(screen.getByText("Searched the code 1 times")).toBeInTheDocument();
    expect(screen.getByText("1 call · search")).toBeInTheDocument();
    expect(screen.getByText(/Grouped by operation label/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Outline" }));
    expect(screen.getByText(/First question · Focus the dialog on open\./)).toBeInTheDocument();
    expect(screen.getByText("Answered")).toBeInTheDocument();
    expect(screen.getByText(/A: Focus order audited/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Timeline" }));
    expect(screen.getByText(/Context assembled/)).toBeInTheDocument();
    expect(screen.getByText(/Conversation compacted/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Search" }));
    const input = screen.getByRole("searchbox", { name: /Search U2 · Builder's loaded transcript/ });
    await user.type(input, "dialog{Enter}");
    expect(await screen.findByText(/2 results in the loaded transcript/)).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "This worker" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "All chats" })).toBeInTheDocument();
    expect(screen.getByText(/Switch to All chats to search whole messages across chats/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Jump to / })).toBeNull();
    await user.click(screen.getByRole("tab", { name: "History" }));
    expect(screen.getByText(/brief only/)).toBeInTheDocument();
    expect(screen.getByText(/unfinished turns, later messages, other workspaces, and inherited permissions/)).toBeInTheDocument();
  });

  it("shows skill load receipts, partial reads and unavailable pinned skills as delivery evidence only", async () => {
    const user = userEvent.setup();
    const sha = (char: string) => char.repeat(64);
    const runWire = (seq: number, event: WireThreadEvent["event"]): WireThreadEvent => ({ seq, thread_id: "w2", run_id: "r1", ts: at(10, 20, seq), event } as WireThreadEvent);
    const events: WireThreadEvent[] = [
      ...evidence,
      runWire(20, { type: "RUN_STARTED", threadId: "w2", runId: "r1" }),
      runWire(21, { type: "CUSTOM", name: "skill.loaded", value: { skill_id: "orbyn-ui-design", source: "library", digest: sha("a"), library_revision: "b".repeat(40), file: "SKILL.md", original_digest: sha("a"), original_bytes: 2000, delivered_bytes: 2000, truncated: false, pinned: true } as never }),
      runWire(22, { type: "CUSTOM", name: "skill.loaded", value: { skill_id: "how", source: "device", digest: sha("d"), library_revision: null, file: "references/guide.md", original_digest: sha("e"), original_bytes: 10000, delivered_bytes: 1500, truncated: true, pinned: true } as never }),
      runWire(23, { type: "CUSTOM", name: "skill.unavailable", value: { skill_id: "review", source: "library", file: "SKILL.md", reason: "revoked", pinned: true } as never }),
      runWire(24, { type: "RUN_FINISHED", threadId: "w2", runId: "r1", outcome: { type: "success" } }),
    ];
    setup({ evidenceEvents: events });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    const panel = screen.getByRole("tabpanel", { name: "Context" });
    expect(within(panel).getByText("orbyn-ui-design")).toBeInTheDocument();
    expect(within(panel).getByText("Delivered")).toBeInTheDocument();
    expect(within(panel).getByText("Partial read")).toBeInTheDocument();
    expect(within(panel).getByText(/delivered 1500 of 10000 bytes/)).toBeInTheDocument();
    expect(within(panel).getByText("review")).toBeInTheDocument();
    expect(within(panel).getByText("Unavailable")).toBeInTheDocument();
    expect(within(panel).getByText(/Library · revoked/)).toBeInTheDocument();
    expect(within(panel).getByText("Not loaded.")).toBeInTheDocument();
    expect(within(panel).getByText("Skill body delivered.")).toBeInTheDocument();
  });

  it("prefers the session view's service-attested context record and shows bytes, counts, discovery, omissions and restore", async () => {
    const user = userEvent.setup();
    const sessionContext = {
      at: at(10, 27), schema: 1, attempt_id: "r2", engine: "claude", context_sent: true, after_compaction: true,
      instructions_state: null, instructions_complete: false,
      omitted: ["docs/CLAUDE.md"], required_restored: ["instructions", "brief", "orbyn_context"],
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "included_by_orbyn", version: "9f2c00000000000041be", bytes: 1200, included: true, unchanged: true },
        { kind: "instruction", name: "CLAUDE.md", origin: "checkout", evidence: "unknown", version: "1234567890abcdef", bytes: 900, included: false },
        { kind: "skills", name: "selected_skills", origin: "skills_inventory", evidence: "selected", version: "0d3f0000000000008b64", count: 12, required: ["orbyn-ui-design"] },
        { kind: "provider", name: "provider_context", origin: "claude", evidence: "unknown", note: "The provider owns its prompt and reports no delivery receipt; inclusion by Orbyn is not confirmation that a provider delivered or the model applied it." },
      ],
    } as unknown as SessionContext;
    // Even with no raw context event loaded, the session view's record is shown (the raw event here is another attempt).
    setup({ sessionContext });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    expect(screen.getByRole("button", { name: /Explain execution/ })).toHaveTextContent("Context · 4 sources");
    const panel = screen.getByRole("tabpanel", { name: "Context" });
    expect(panel).toHaveTextContent("Attempt r2");
    expect(panel).toHaveTextContent("Engine claude");
    expect(panel).toHaveTextContent("Assembled 10:27");
    expect(panel).toHaveTextContent("Context Sent");
    expect(panel).toHaveTextContent("Restored after compaction");
    expect(within(panel).getByText("Instruction discovery: partial")).toBeInTheDocument();
    expect(within(panel).getByText("Partial scan of checkout instruction files.")).toBeInTheDocument();
    expect(within(panel).getByText("Omitted instructions · 1")).toBeInTheDocument();
    expect(within(panel).getByText("docs/CLAUDE.md")).toBeInTheDocument();
    expect(within(panel).getByText(/Required restored: instructions, brief, orbyn_context/)).toBeInTheDocument();
    expect(within(panel).getByText(/Replayed tool calls Unknown/)).toBeInTheDocument();
    await user.click(within(panel).getByRole("button", { name: /Show 1 unchanged source/ }));
    expect(within(panel).getByText("AGENTS.md")).toBeInTheDocument();
    expect(within(panel).getByText(/1,200 bytes/)).toBeInTheDocument();
    expect(within(panel).getByText(/12 selected/)).toBeInTheDocument();
    expect(within(panel).getAllByText(/required: orbyn-ui-design/).length).toBeGreaterThan(0);
    expect(within(panel).getByText("Selected skills · 12")).toBeInTheDocument();
    expect(within(panel).getByText(/Context unavailable · The provider owns its prompt/)).toBeInTheDocument();
    // The session record for a different attempt is never merged with the raw event (which has r1 here).
    expect(panel).not.toHaveTextContent("Task T000");
  });

  it("shows the session record even when the loaded transcript has no raw context event", async () => {
    const user = userEvent.setup();
    setup({
      evidenceEvents: [],
      sessionContext: {
        at: at(10, 27), schema: 1, attempt_id: "r3", context_sent: false, after_compaction: false, instructions_complete: true,
        sources: [{ kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "selected", included: false, note: "This run kind reaches the engine bare." }],
      } as unknown as SessionContext,
    });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    expect(screen.getByRole("button", { name: /Explain execution/ })).toHaveTextContent("Context · 1 source");
    const panel = screen.getByRole("tabpanel", { name: "Context" });
    expect(panel).toHaveTextContent("Context Not sent");
    expect(within(panel).getByText("Instruction discovery: complete")).toBeInTheDocument();
    expect(within(panel).getByText(/Context not sent for this run/)).toBeInTheDocument();
    expect(within(panel).getByText("Orbyn context")).toBeInTheDocument();
    expect(within(panel).getByText(/This run kind reaches the engine bare/)).toBeInTheDocument();
  });

  it("shows recorded engine questions in a Questions tab with advertised choices only and a secret prompt without an answer", async () => {
    const user = userEvent.setup();
    setup({
      questions: [
        {
          id: "q-1", thread_id: "w2", worker_thread_id: "w2", task_id: "T1", state: "pending",
          asked_at: at(10, 10), decided_at: null, answer_option_labels: [],
          prompts: [{ header: "Command approval", question: "Run cargo test -p orbyn-core approval?", options: ["Allow once", "Deny"], multi_select: false, allow_other: true, secret: false }],
        },
        {
          id: "q-2", thread_id: "w2", worker_thread_id: "w2", task_id: null, state: "answered",
          asked_at: at(10, 12), decided_at: at(10, 14), answer_option_labels: ["Allow once"],
          prompts: [{ header: "Scope", question: "Which keyboard checks should run?", options: ["Focus trap", "Narrow layout"], multi_select: true, allow_other: false, secret: false }],
        },
        {
          id: "q-3", thread_id: "w2", worker_thread_id: "w2", task_id: null, state: "answered",
          asked_at: at(10, 16), decided_at: at(10, 18), answer_option_labels: [],
          prompts: [{ header: "Sign-in", question: "Enter the staging passcode", options: [], multi_select: false, allow_other: false, secret: true }],
        },
      ],
    });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    expect(screen.getByRole("button", { name: /Explain execution/ })).toHaveTextContent("3 questions");
    await user.click(screen.getByRole("tab", { name: "Questions" }));
    const panel = screen.getByRole("tabpanel", { name: "Questions" });
    expect(within(panel).getByText("Command approval")).toBeInTheDocument();
    expect(within(panel).getByText("Run cargo test -p orbyn-core approval?")).toBeInTheDocument();
    expect(within(panel).getByText("Allow once")).toBeInTheDocument();
    expect(within(panel).getByText("Pending")).toBeInTheDocument();
    expect(within(panel).getByText("Awaiting answer.")).toBeInTheDocument();
    expect(within(panel).getByText("Other allowed")).toBeInTheDocument();
    expect(within(panel).getByText("Multi-select")).toBeInTheDocument();
    expect(within(panel).getByText("Recorded choice: Allow once.")).toBeInTheDocument();
    expect(within(panel).getByText(/typed free text is never shown/)).toBeInTheDocument();
    expect(within(panel).getByText("Secret · answer never shown")).toBeInTheDocument();
    expect(within(panel).getByText("Answered · secret prompt; the answer value is masked and never shown.")).toBeInTheDocument();
    expect(within(panel).queryByText("staging passcode")).toBeNull();
    expect(within(panel).getAllByText("Worker thread w2").length).toBeGreaterThan(0);
    expect(within(panel).getByText("Task T1")).toBeInTheDocument();
    expect(within(panel).getByText("3 · 1 pending · 2 answered")).toBeInTheDocument();
  });

  it("keeps the Questions tab truthful when the session view has not reported rows", async () => {
    const user = userEvent.setup();
    setup({ questions: null });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    expect(screen.getByRole("button", { name: /Explain execution/ })).not.toHaveTextContent("question");
    await user.click(screen.getByRole("tab", { name: "Questions" }));
    const panel = screen.getByRole("tabpanel", { name: "Questions" });
    expect(within(panel).getByText("Questions unavailable.")).toBeInTheDocument();
    expect(within(panel).getByText(/Not reported for this worker/)).toBeInTheDocument();
  });

  it("says no recorded questions on this worker when the session view reports an empty list", async () => {
    const user = userEvent.setup();
    setup({ questions: [] });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Questions" }));
    const panel = screen.getByRole("tabpanel", { name: "Questions" });
    expect(within(panel).getByText("No questions yet.")).toBeInTheDocument();
  });

  it("shows a since-previous-checkpoint progress report in the Timeline tab from the loaded records only", async () => {
    const user = userEvent.setup();
    const tool = (key: string, seq: number, ts: string, name: string, args: unknown, over: Record<string, unknown> = {}): ThreadItem => ({
      kind: "tool", key, callId: key, seq, ts, runId: "r1", name,
      args: typeof args === "string" ? args : JSON.stringify(args),
      output: "", result: "ok", done: true, exitCode: null, ...over,
    });
    const plan = (key: string, seq: number, ts: string, steps: { text: string; status: string | null }[]): ThreadItem => ({
      kind: "plan", key, seq, ts, runId: "r1", steps,
    });
    const progressItems: ThreadItem[] = [
      plan("plan:0", 1, at(10, 0), [{ text: "Read code", status: "completed" }, { text: "Add focus trap", status: "in_progress" }, { text: "Update handler", status: "pending" }]),
      tool("t1", 3, at(10, 2), "Bash", { command: "npm test -- keyboard" }, { result: "12 passed", exitCode: 0, outcome: "success" }),
      tool("t2", 4, at(10, 3), "Bash", { command: "cargo test -p orbyn-core approval" }, { result: "1 failed", exitCode: 1, outcome: "failure" }),
      tool("t3", 5, at(10, 4), "Edit", { file_path: "src/narrow.ts" }, { result: "ok", outcome: "success" }),
      { kind: "diff", key: "diff:1", seq: 6, ts: at(10, 4, 30), runId: "r1", files: [{ path: "src/narrow.ts", additions: 18, deletions: 4 }, { path: "docs/shared.md", additions: 22, deletions: 0 }] } as ThreadItem,
      plan("plan:1", 7, at(10, 5), [{ text: "Read code", status: "completed" }, { text: "Add focus trap", status: "completed" }, { text: "Update handler", status: "in_progress" }, { text: "Document controls", status: "pending" }]),
      {
        kind: "approval", key: "ap:1", seq: 8, ts: at(10, 6), runId: "r1",
        approval: { id: "ap-1", thread_id: "w2", run_id: "r1", kind: "command", summary: "Run the approval fixture", detail: null, state: "pending", decided_by: null, decided_at: null, created_at: at(10, 6), via: null },
      } as ThreadItem,
      { kind: "notice", key: "n:1", seq: 9, ts: at(10, 7), runId: "r1", tone: "error", text: "Run failed: provider closed", code: null } as ThreadItem,
    ];
    const questions: SessionQuestion[] = [{
      id: "q-1", thread_id: "w2", worker_thread_id: "w2", task_id: "T1", state: "pending", asked_at: at(10, 5), decided_at: null, answer_option_labels: [],
      prompts: [{ header: "Command approval", question: "Run the keyboard fixture?", options: ["Allow once", "Deny"], multi_select: false, allow_other: false, secret: false }],
    }];
    setup({
      items: progressItems,
      evidenceEvents: [
        custom(2, "context.compacting", {}, at(10, 0, 59)),
        custom(2, "context.compacted", { beforeTokens: 18100, afterTokens: 10420 }, at(10, 1)),
        custom(3, "context.injection", { instructions: { complete: false, omitted: ["docs/CLAUDE.md"] } }, at(10, 2)),
        custom(10, "context.compaction_failed", { message: "provider closed" }, at(10, 8)),
      ],
      questions,
    });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Timeline" }));
    const panel = screen.getByRole("tabpanel", { name: "Timeline" });
    expect(within(panel).getByText("Since previous checkpoint")).toBeInTheDocument();
    expect(panel).toHaveTextContent("Previous committed checkpoint 10:01 · 18,100 → 10,420 tokens · 10:01 → 10:08 · 7 min");
    expect(panel).toHaveTextContent("3 calls");
    expect(within(panel).getByText("Commands 2")).toBeInTheDocument();
    expect(within(panel).getByText("Edits 1")).toBeInTheDocument();
    expect(within(panel).getByText("src/narrow.ts")).toBeInTheDocument();
    expect(within(panel).getByText("+18 −4")).toBeInTheDocument();
    expect(within(panel).getByText("docs/shared.md")).toBeInTheDocument();
    expect(within(panel).getByText("+22 −0")).toBeInTheDocument();
    expect(panel).toHaveTextContent("1 passed · 1 failed");
    expect(within(panel).getByText("Passed")).toBeInTheDocument();
    expect(within(panel).getByText("Failed")).toBeInTheDocument();
    expect(within(panel).getByText("npm test -- keyboard")).toBeInTheDocument();
    expect(within(panel).getAllByText("cargo test -p orbyn-core approval").length).toBeGreaterThan(0);
    expect(within(panel).getByText("Approval pending · Run the approval fixture")).toBeInTheDocument();
    expect(within(panel).getByText("Question pending · Command approval — Run the keyboard fixture?")).toBeInTheDocument();
    expect(panel).toHaveTextContent("Error · Run failed: provider closed");
    expect(within(panel).getByText("Instruction discovery incomplete")).toBeInTheDocument();
    expect(within(panel).getByText("Context omitted · docs/CLAUDE.md")).toBeInTheDocument();
    expect(within(panel).getByText("Compaction failed; history remains readable")).toBeInTheDocument();
    expect(panel).toHaveTextContent("Added 1 · Changed 2");
    expect(within(panel).getByText("Document controls")).toBeInTheDocument();
    expect(panel).toHaveTextContent("in progress → complete");
    expect(panel).toHaveTextContent("Worker to-dos");
    expect(panel).toHaveTextContent("Latest worker to-dos: 2 complete · 1 in progress · 1 pending");
    // The event timeline below the card is unchanged in order.
    expect(within(panel).getByText(/Conversation compacted/)).toBeInTheDocument();
  });

  it("shows honest empty progress copy with no prior committed checkpoint or no activity after it", async () => {
    const user = userEvent.setup();
    const first = setup({ items: [], evidenceEvents: [custom(1, "context.compaction_failed", { message: "provider closed" }, at(10, 0))], questions: [] });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Timeline" }));
    const firstPanel = screen.getByRole("tabpanel", { name: "Timeline" });
    expect(within(firstPanel).getByText("Since previous checkpoint")).toBeInTheDocument();
    expect(firstPanel).toHaveTextContent("No checkpoints yet.");
    first.unmount();

    setup({ items: [], evidenceEvents: [custom(1, "context.compacting", {}, at(10, 0)), custom(2, "context.compacted", { beforeTokens: 1800, afterTokens: 900 }, at(10, 1))], questions: [] });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Timeline" }));
    const secondPanel = screen.getByRole("tabpanel", { name: "Timeline" });
    expect(secondPanel).toHaveTextContent("Previous committed checkpoint 10:01 · 1,800 → 900 tokens");
    expect(secondPanel).toHaveTextContent("No activity since checkpoint 10:01.");
  });

  it("navigates execution detail tabs with roving tabIndex and Arrow/Home/End keys", async () => {
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));

    const tabs = within(screen.getByRole("tablist", { name: "Execution details" })).getAllByRole("tab");
    expect(tabs[0]).toHaveAttribute("tabindex", "0");
    expect(tabs.slice(1).every((t) => t.getAttribute("tabindex") === "-1")).toBe(true);

    tabs[0]!.focus();
    await user.keyboard("{ArrowRight}");
    expect(tabs[1]).toHaveFocus();
    expect(tabs[1]).toHaveAttribute("aria-selected", "true");
    expect(tabs[1]).toHaveAttribute("tabindex", "0");
    expect(tabs[0]).toHaveAttribute("tabindex", "-1");

    await user.keyboard("{End}");
    const last = tabs[tabs.length - 1]!;
    expect(last).toHaveFocus();
    expect(last).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Home}");
    expect(tabs[0]).toHaveFocus();
    expect(tabs[0]).toHaveAttribute("aria-selected", "true");
  });

  it("counts only committed checkpoints in the Explain execution header across running, failed, cancelled, and mixed attempts", () => {
    const cases: Array<{ label: string; events: WireThreadEvent[]; expected: string | null }> = [
      { label: "running only", events: [custom(1, "context.compacting", {}, at(10, 0))], expected: null },
      {
        label: "failed only",
        events: [custom(1, "context.compacting", {}, at(10, 0)), custom(2, "context.compaction_failed", { cancelled: false, message: "boom" }, at(10, 1))],
        expected: null,
      },
      {
        label: "cancelled only",
        events: [custom(1, "context.compacting", {}, at(10, 0)), custom(2, "context.compaction_failed", { cancelled: true }, at(10, 1))],
        expected: null,
      },
      {
        label: "mixed committed + failed + running",
        events: [
          custom(1, "context.compacting", {}, at(10, 0)),
          custom(2, "context.compacted", { beforeTokens: 1000, afterTokens: 500 }, at(10, 1)),
          custom(3, "context.compacting", {}, at(10, 2)),
          custom(4, "context.compaction_failed", { cancelled: false }, at(10, 3)),
          custom(5, "context.compacting", {}, at(10, 4)),
        ],
        expected: "1 checkpoint",
      },
      {
        label: "two committed",
        events: [
          custom(1, "context.compacting", {}, at(10, 0)),
          custom(2, "context.compacted", { beforeTokens: 1000, afterTokens: 500 }, at(10, 1)),
          custom(3, "context.compacting", {}, at(10, 2)),
          custom(4, "context.compacted", { beforeTokens: 900, afterTokens: 400 }, at(10, 3)),
        ],
        expected: "2 checkpoints",
      },
    ];
    for (const c of cases) {
      const view = setup({ evidenceEvents: c.events });
      const toggle = screen.getByRole("button", { name: /Explain execution/ });
      if (c.expected) expect(toggle, c.label).toHaveTextContent(c.expected);
      else expect(toggle.textContent, c.label).not.toMatch(/checkpoint/);
      view.unmount();
    }
  });

  it("scrolls the explain panel into view when opened or switched to Timeline without moving tab focus", async () => {
    const scrollIntoView = vi.fn();
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = scrollIntoView;
    try {
      const user = userEvent.setup();
      setup();
      await user.click(screen.getByRole("button", { name: /Explain execution/ }));
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
      scrollIntoView.mockClear();

      const timelineTab = screen.getByRole("tab", { name: "Timeline" });
      await user.click(timelineTab);
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
      expect(timelineTab).toHaveFocus();
      expect(screen.getByRole("tabpanel", { name: "Timeline" })).toBeInTheDocument();
    } finally {
      Element.prototype.scrollIntoView = original;
    }
  });
});
