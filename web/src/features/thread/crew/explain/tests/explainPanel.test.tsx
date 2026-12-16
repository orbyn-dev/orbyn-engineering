import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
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

function setup(over: Partial<{ items: ThreadItem[]; evidenceEvents: WireThreadEvent[]; live: boolean; trusted: boolean }> = {}) {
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
    expect(within(panel).getByText(/does not prove the instruction was followed/)).toBeInTheDocument();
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
    expect(within(panel).getAllByText(/Run context not sent \(bare run kind\)/).length).toBeGreaterThan(0);
    expect(within(panel).getByText(/Required restored: instructions, brief/)).toBeInTheDocument();
    expect(within(panel).getByText(/0 tool calls replayed/)).toBeInTheDocument();
    unmount();
    // Untrusted/imported threads hide context evidence instead of rendering it.
    setup({ evidenceEvents: events, trusted: false });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    expect(screen.getByText(/Context evidence is hidden for an untrusted, imported or removed-project thread/)).toBeInTheDocument();
    expect(screen.queryByText("AGENTS.md")).toBeNull();
  });

  it("shows committed compaction checkpoints without inventing covered items or savings", async () => {
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Compaction" }));
    const panel = screen.getByRole("tabpanel", { name: "Compaction" });
    expect(within(panel).getByText("Conversation compacted · 18,100 → 10,420 tokens")).toBeInTheDocument();
    expect(within(panel).getByText("Unavailable")).toBeInTheDocument();
    expect(within(panel).getByText("Unavailable · the event carries no safe preview")).toBeInTheDocument();
    expect(within(panel).getByText(/not a savings claim/)).toBeInTheDocument();
    expect(within(panel).queryByText(/3 history items/)).toBeNull();
  });

  it("shows a cancelled compaction as never complete and a missing record as unavailable", async () => {
    const user = userEvent.setup();
    setup({ evidenceEvents: [custom(1, "context.compacting", {}, at(10, 50)), custom(2, "context.compaction_failed", { cancelled: true }, at(10, 51))] });
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Compaction" }));
    expect(screen.getByText("Compaction cancelled")).toBeInTheDocument();
    expect(screen.getByText(/never complete/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Context" }));
    expect(screen.getAllByText(/Context unavailable\./).length).toBeGreaterThan(0);
    expect(screen.getByText(/no valid context-injection record yet/)).toBeInTheDocument();
  });

  it("groups tool calls, shows the outline and the event timeline, and searches only loaded records", async () => {
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Tool calls" }));
    expect(screen.getByText("Searched the code 1 times")).toBeInTheDocument();
    expect(screen.getByText("1 call · search")).toBeInTheDocument();
    expect(screen.getByText(/no trusted provider parent call ID yet/)).toBeInTheDocument();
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
    expect(screen.getByText(/no service session-search endpoint yet/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Jump" })).toBeNull();
    await user.click(screen.getByRole("tab", { name: "History" }));
    expect(screen.getByText(/brief only/)).toBeInTheDocument();
    expect(screen.getByText(/never inherits the Chief's unfinished context or permissions/)).toBeInTheDocument();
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
    expect(within(panel).getByText(/never replaced by a same-named skill/)).toBeInTheDocument();
    expect(within(panel).getByText(/Delivery proves the skill body was served, not that the model used or followed it/)).toBeInTheDocument();
  });
});
