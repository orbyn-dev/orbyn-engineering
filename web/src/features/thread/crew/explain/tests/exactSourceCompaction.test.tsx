import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import { ExplainPanel } from "../ExplainPanel";

/**
 * Synthetic-exact reproduction of the recorded-shape compaction payloads (#3574).
 * Recorded payload availability (W4 R2 evidence, round24-r2-covered-counts.md):
 * - Claude: before/after tokens only; no covered item/token count.
 * - Codex: no covered count and no before/after tokens.
 * - OpenCode: summarize-call tokens/cost only (900 in + 120 out = 1,020 tokens / $0.0042);
 *   no covered/before/after counts.
 * - ACP/Antigravity: before/after tokens only when the agent sends them; no covered fields
 *   (no ACP-specific recorded payload exists beyond the shared provider-none note).
 * - Pi: derived 8 items from the retained branch, 1,901 -> 1,890 tokens; covered tokens not reported.
 * - DSH: exact 9 items + estimated 4,210 tokens from DSH's local session log (prune: 1 item / 210);
 *   not forwarded over ACP.
 * These fixtures reproduce those shapes; they are not live source captures.
 */
const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();
const custom = (seq: number, name: string, value: unknown, ts = at(10, 27)): WireThreadEvent => ({
  seq, thread_id: "w2", run_id: "r1", ts, event: { type: "CUSTOM", name, value: value as JsonValue },
} as WireThreadEvent);

async function openCompaction(events: WireThreadEvent[]) {
  const user = userEvent.setup();
  render(<ExplainPanel botName="U2 · Builder" items={[]} evidenceEvents={events} entries={[]} live={false} cancelled={false} trusted workerThreadId="w2" />);
  await user.click(screen.getByRole("button", { name: /Explain execution/ }));
  await user.click(screen.getByRole("tab", { name: "Compaction" }));
  return screen.getByRole("tabpanel", { name: "Compaction" });
}

const compacted = (seq: number, value: Record<string, unknown>, hour: number, minute: number, second = 5) =>
  custom(seq, "context.compacted", value, at(hour, minute, second));

describe("Synthetic-exact compaction payload matrix (#3574)", () => {
  it("Claude + ACP: before/after tokens only; no covered count; shared provider-none note names Claude, Codex, ACP and DSH", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 56, 50)),
      compacted(2, { trigger: "manual", beforeTokens: 120_000, afterTokens: 4_500 }, 10, 57),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).not.toHaveAttribute("data-engine");
    expect(within(card).getByText("Conversation compacted · 120,000 → 4,500 tokens")).toBeInTheDocument();
    expect(within(card).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(card).getByText(/Claude's compact boundary reports before\/after tokens and kept-message UUIDs but no covered count/)).toBeInTheDocument();
    expect(within(card).getByText(/Codex's contextCompaction item carries no count or before\/after tokens/)).toBeInTheDocument();
    expect(within(card).getByText(/ACP, Antigravity and other agents send no covered count/)).toBeInTheDocument();
    expect(within(card).getByText(/Before\/after tokens appear only when the provider sends them; unavailable is never shown as 0/)).toBeInTheDocument();
    expect(within(card).queryByText("Covered tokens")).toBeNull();
    expect(within(card).queryByText(/covered tokens/i)).toBeNull();
  });

  it("Codex: no covered count and no before/after tokens; Unavailable is never zero", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 58, 50)),
      compacted(2, { trigger: "auto" }, 10, 59),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(within(card).getByText("Conversation compacted")).toBeInTheDocument();
    expect(within(card).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(card).getAllByText("Unavailable")).toHaveLength(2);
    expect(within(card).queryByText(/\d+ tokens/)).toBeNull();
    cleanup();
  });

  it("OpenCode: summarize-call 1,020 tokens / $0.0042 kept separate from covered history", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 7, 50)),
      compacted(2, {
        trigger: "manual", summary: "OpenCode compaction summary", summarizationModel: "opencode/big-pickle",
        summarizationTokens: { input: 900, output: 120 }, summarizationCostUsd: 0.0042,
      }, 10, 8),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-engine", "opencode");
    expect(within(card).getByText("Conversation compacted · OpenCode")).toBeInTheDocument();
    expect(within(card).getByText("OpenCode · Manual · checkpoint 10:08 · counts not reported")).toBeInTheDocument();
    expect(within(card).getAllByText("Not reported by this provider")).toHaveLength(2);
    expect(within(card).getByText("Covered tokens")).toBeInTheDocument();
    expect(within(card).getAllByText("Unavailable")).toHaveLength(2);
    const usage = card.querySelector("[data-summarize-usage]") as HTMLElement;
    expect(usage).toHaveTextContent("Summarize call: 1,020 tokens · $0.0042 — the summarize call's own usage, not covered history or a saving.");
    expect(usage).toHaveAttribute("title", "Summarize model: opencode/big-pickle");
    expect(within(card).getByText(/OpenCode reports no covered item\/token counts/)).toBeInTheDocument();
    expect(within(card).getByText(/never shown as covered counts or savings/)).toBeInTheDocument();
    expect(within(card).queryByText(/2,440|18,100|10,420/)).toBeNull();
    cleanup();
  });

  it("Pi: derived 8 items, 1,901 -> 1,890 tokens, covered tokens Not reported; no fabricated estimate", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 25, 50)),
      compacted(2, { trigger: "manual", beforeTokens: 1_901, afterTokens: 1_890, coveredItems: 8, coveredItemsSource: "derived", summary: "Pi retained-branch note" }, 10, 26),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-engine", "pi");
    expect(within(card).getByText("Conversation compacted · 8 history items · 1,901 → 1,890 tokens")).toBeInTheDocument();
    expect(within(card).getByText("Pi · Manual · checkpoint 10:26 · items derived from retained branch")).toBeInTheDocument();
    expect(within(card).getByText("8 history items")).toBeInTheDocument();
    expect(within(card).getByText("1,901 tokens")).toBeInTheDocument();
    expect(within(card).getByText("1,890 tokens")).toBeInTheDocument();
    expect(within(card).getByText("Covered tokens")).toBeInTheDocument();
    expect(within(card).getByText("Not reported by this provider")).toBeInTheDocument();
    expect(within(card).queryByText(/~\d/)).toBeNull();
    cleanup();
  });

  it("DSH: exact 9 items + estimated 4,210 tokens from local session log; prune is 1 item / 210 tokens", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 47, 50)),
      compacted(2, { trigger: "auto", coveredItems: 9, coveredItemsSource: "deepseek-session-log", coveredTokens: 4_210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", compactionId: "cmp-ds-1" }, 10, 48),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-engine", "deepseek");
    expect(card).toHaveAttribute("data-source", "deepseek-session-log");
    expect(within(card).getByText("Conversation compacted · 9 history items")).toBeInTheDocument();
    expect(within(card).getByText("DeepSeek · Automatic · checkpoint 10:48 · reads from DSH local session log")).toBeInTheDocument();
    expect(within(card).getByText("9 history items")).toBeInTheDocument();
    expect(within(card).getByText("exact · DSH local session log")).toBeInTheDocument();
    expect(within(card).getByText("~4,210 tokens")).toBeInTheDocument();
    expect(within(card).getByText("estimated from DSH shadow price · not provider-reported; not a saving")).toBeInTheDocument();
    expect(within(card).getByText(/not forwarded over ACP/)).toBeInTheDocument();
    cleanup();

    const prunePanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 49, 50)),
      compacted(2, { trigger: "auto", coveredItems: 1, coveredItemsSource: "deepseek-session-log", coveredTokens: 210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", prune: true }, 10, 50),
    ]);
    const pruneCard = prunePanel.querySelector(".crew-explain-card") as HTMLElement;
    expect(within(pruneCard).getByText("Tool results pruned · 1 history item")).toBeInTheDocument();
    expect(within(pruneCard).getByText("DeepSeek · Automatic · checkpoint 10:50 · tool results pruned · DSH local session log")).toBeInTheDocument();
    expect(within(pruneCard).getByText("~210 tokens")).toBeInTheDocument();
    expect(within(pruneCard).queryByText("Checkpoint summary")).toBeNull();
    expect(within(pruneCard).getByText(/Tool results were pruned; no summary text was copied\./)).toBeInTheDocument();
    cleanup();
  });

  it("generic replay row keeps 18,100 -> 10,420 / 3 items without turning replay fields into live covered tokens", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 27, 30)),
      compacted(2, { beforeTokens: 18_100, afterTokens: 10_420, coveredItems: 3, coveredTokens: 8_806, summary: "safe summary text" }, 10, 27, 38),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).not.toHaveAttribute("data-engine");
    expect(within(card).getByText("Conversation compacted · 18,100 → 10,420 tokens")).toBeInTheDocument();
    expect(within(card).getByText("3 history items")).toBeInTheDocument();
    expect(within(card).queryByText("Covered tokens")).toBeNull();
    expect(within(card).queryByText(/8,806/)).toBeNull();
    expect(within(card).getByText(/replay fixture fields are not live telemetry/)).toBeInTheDocument();
    cleanup();
  });
});
