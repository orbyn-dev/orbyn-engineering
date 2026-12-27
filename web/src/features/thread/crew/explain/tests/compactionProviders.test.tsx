import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import { ExplainPanel } from "../ExplainPanel";

const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();
const custom = (seq: number, name: string, value: unknown, ts = at(10, 27)): WireThreadEvent => ({
  seq, thread_id: "w2", run_id: "r1", ts, event: { type: "CUSTOM", name, value: value as JsonValue },
} as WireThreadEvent);

async function openCompaction(events: WireThreadEvent[]) {
  const user = userEvent.setup();
  render(
    <ExplainPanel
      botName="U2 · Builder"
      items={[]}
      evidenceEvents={events}
      entries={[]}
      live={false}
      cancelled={false}
      trusted
      workerThreadId="w2"
    />,
  );
  await user.click(screen.getByRole("button", { name: /Explain execution/ }));
  await user.click(screen.getByRole("tab", { name: "Compaction" }));
  return screen.getByRole("tabpanel", { name: "Compaction" });
}

describe("Explain Compaction provider states", () => {
  it("OpenCode: no covered/before/after counts, reason in meta, and summarize-call usage clearly separated", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 7, 50)),
      custom(2, "context.compacted", {
        trigger: "manual", summary: "OpenCode compaction summary", summarizationModel: "opencode/big-pickle",
        summarizationTokens: { input: 1200, output: 300, reasoning: 40, cacheRead: 800, cacheWrite: 100 }, summarizationCostUsd: 0.0123,
      }, at(10, 8, 5)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-engine", "opencode");
    expect(card).toHaveAttribute("data-status", "committed");
    expect(within(card).getByText("Conversation compacted · OpenCode")).toBeInTheDocument();
    expect(within(card).getByText("OpenCode · Manual · checkpoint 10:08 · counts not reported")).toBeInTheDocument();
    expect(within(card).getAllByText("Not reported by this provider")).toHaveLength(2);
    expect(within(card).getByText("Covered tokens")).toBeInTheDocument();
    expect(within(card).getAllByText("Unavailable")).toHaveLength(2);
    const usage = card.querySelector("[data-summarize-usage]") as HTMLElement;
    expect(usage).toHaveTextContent("Summarize call: 2,440 tokens · $0.0123");
    expect(usage).toHaveAttribute("title", "Summarize model: opencode/big-pickle");
    // The summarize call's buckets are never shown as covered/before/after tokens.
    expect(within(card).queryByText("2,440 tokens")).toBeNull();
    expect(within(card).queryByText(/18,100|10,420/)).toBeNull();
    cleanup();

    // Missing summarize-call buckets are omitted rather than zeroed.
    const partialPanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 7, 50)),
      custom(2, "context.compacted", {
        trigger: "manual", summary: "OpenCode compaction summary", summarizationModel: "opencode/big-pickle",
        summarizationTokens: { input: 900, output: 120 }, summarizationCostUsd: 0.0042,
      }, at(10, 8, 5)),
    ]);
    const partialUsage = partialPanel.querySelector("[data-summarize-usage]") as HTMLElement;
    expect(partialUsage).toHaveTextContent("Summarize call: 1,020 tokens · $0.0042");
    expect(partialUsage).toHaveAttribute("title", "Summarize model: opencode/big-pickle");
  });

  it("OpenCode: failed compaction shows the honest failed card and the provider's bounded message, never counts", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 7, 50)),
      custom(2, "context.compaction_failed", { trigger: "auto", cancelled: false, message: "OpenCode compaction failed: context window too small" }, at(10, 8, 5)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-status", "failed");
    expect(within(card).getByText("Compaction failed")).toBeInTheDocument();
    expect(within(card).getByText("No checkpoint written. History is unchanged.")).toBeInTheDocument();
    expect(within(card).getByText("Recorded error: OpenCode compaction failed: context window too small")).toBeInTheDocument();
    expect(within(card).queryByText(/Not reported by this provider/)).toBeNull();
    expect(within(card).queryByText(/Summarize call/)).toBeNull();
  });

  it("Pi: derived item count with firstKeptEntryId basis, covered tokens not reported, and no fabricated estimate", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 25, 50)),
      custom(2, "context.compacted", {
        trigger: "manual", beforeTokens: 1901, afterTokens: 1890, coveredItems: 8, coveredItemsSource: "derived", summary: "Pi retained-branch note",
      }, at(10, 26, 5)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-engine", "pi");
    expect(within(card).getByText("Conversation compacted · 8 history items · 1,901 → 1,890 tokens")).toBeInTheDocument();
    expect(within(card).getByText("Pi · Manual · checkpoint 10:26 · items derived from retained branch")).toBeInTheDocument();
    expect(within(card).getByText("8 history items")).toBeInTheDocument();
    expect(within(card).getByText("derived from retained branch")).toBeInTheDocument();
    expect(within(card).getByText("Covered tokens")).toBeInTheDocument();
    expect(within(card).getByText("Not reported by this provider")).toBeInTheDocument();
    expect(within(card).getByText("1,901 tokens")).toBeInTheDocument();
    expect(within(card).getByText("1,890 tokens")).toBeInTheDocument();
    expect(within(card).getByText("Pi retained-branch note")).toBeInTheDocument();
    expect(within(card).getByText("Derived from active-branch entries before the checkpoint.")).toBeInTheDocument();
    expect(within(card).queryByText(/~\d/)).toBeNull();
  });

  it("Pi: 0 is a legitimate derived count, absent derivation stays Not reported, and unresolved provenance falls back safely", async () => {
    const zeroPanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 20)),
      custom(2, "context.compacted", { trigger: "auto", coveredItems: 0, coveredItemsSource: "derived" }, at(10, 21)),
    ]);
    expect(within(zeroPanel).getByText("Conversation compacted · 0 history items")).toBeInTheDocument();
    expect(within(zeroPanel).getByText("0 history items")).toBeInTheDocument();
    expect(within(zeroPanel).getByText("Pi · Automatic · checkpoint 10:21 · items derived from retained branch")).toBeInTheDocument();
    cleanup();
    // source present but count absent: Pi row, honest Not reported, no invented 0.
    const missingPanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 30)),
      custom(2, "context.compacted", { trigger: "auto", coveredItemsSource: "derived", beforeTokens: 900, afterTokens: 800 }, at(10, 31)),
    ]);
    const missing = missingPanel.querySelector(".crew-explain-card[data-engine='pi']") as HTMLElement;
    expect(missing).toBeTruthy();
    expect(within(missing).getByText("Pi · Automatic · checkpoint 10:31 · counts not reported")).toBeInTheDocument();
    expect(within(missing).getAllByText("Not reported by this provider")).toHaveLength(2);
    cleanup();
    // No provenance marker: stays on the existing generic no-count card (never mislabeled as Pi, no fake count).
    const unresolvedPanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 35)),
      custom(2, "context.compacted", { trigger: "auto", beforeTokens: 900, afterTokens: 800 }, at(10, 36)),
    ]);
    expect(unresolvedPanel.querySelector(".crew-explain-card[data-engine='pi']")).toBeNull();
    expect(within(unresolvedPanel).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(unresolvedPanel).getByText("Conversation compacted · 900 → 800 tokens")).toBeInTheDocument();
  });

  it("Pi: refused /compact is an honest failed card with the provider message and no counts", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 25, 50)),
      custom(2, "context.compaction_failed", { trigger: "manual", cancelled: false, message: "Compaction failed: Nothing to compact (session too small)" }, at(10, 26, 5)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-status", "failed");
    expect(within(card).getByText("Compaction failed")).toBeInTheDocument();
    expect(within(card).getByText("Recorded error: Compaction failed: Nothing to compact (session too small)")).toBeInTheDocument();
    expect(within(card).queryByText(/history items|Covered tokens/)).toBeNull();
  });

  it("DeepSeek: live exact items + estimated tokens + provenance; summary row and no future label", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 47, 50)),
      custom(2, "context.compacted", {
        trigger: "auto", coveredItems: 9, coveredItemsSource: "deepseek-session-log", coveredTokens: 4210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", compactionId: "cmp-ds-1",
      }, at(10, 48, 5)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).toHaveAttribute("data-engine", "deepseek");
    expect(card).toHaveAttribute("data-source", "deepseek-session-log");
    expect(card).toHaveAttribute("data-status", "committed");
    expect(within(card).getByText("Conversation compacted · 9 history items")).toBeInTheDocument();
    expect(within(card).getByText("DeepSeek · Automatic · checkpoint 10:48 · reads from DSH local session log")).toBeInTheDocument();
    expect(within(card).getByText("9 history items")).toBeInTheDocument();
    expect(within(card).getByText("exact · DSH local session log")).toBeInTheDocument();
    expect(within(card).getByText("~4,210 tokens")).toBeInTheDocument();
    expect(within(card).getByText("estimated from DSH shadow price · not provider-reported; not a saving")).toBeInTheDocument();
    expect(within(card).getByText("Not copied · counts read from DSH's local session log")).toBeInTheDocument();
    expect(within(card).getByText("Counts read from local session log; covered tokens are estimated.")).toBeInTheDocument();
    expect(within(card).queryByText(/future|not live/i)).toBeNull();
    expect(card.textContent).not.toContain("deepseek-session-log");
  });

  it("DeepSeek: prune row says Tool results pruned and omits the summary cell; missing tokens stay Not reported", async () => {
    const prunePanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 49, 50)),
      custom(2, "context.compacted", {
        trigger: "auto", coveredItems: 1, coveredItemsSource: "deepseek-session-log", coveredTokens: 210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", prune: true,
      }, at(10, 50, 5)),
    ]);
    const pruneCard = prunePanel.querySelector(".crew-explain-card") as HTMLElement;
    expect(within(pruneCard).getByText("Tool results pruned · 1 history item")).toBeInTheDocument();
    expect(within(pruneCard).getByText("DeepSeek · Automatic · checkpoint 10:50 · tool results pruned · DSH local session log")).toBeInTheDocument();
    expect(within(pruneCard).getByText("~210 tokens")).toBeInTheDocument();
    expect(within(pruneCard).queryByText("Checkpoint summary")).toBeNull();
    expect(within(pruneCard).getByText("Tool results pruned; counts read from local session log.")).toBeInTheDocument();
    cleanup();

    const noTokenPanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 52, 50)),
      custom(2, "context.compacted", { trigger: "manual", coveredItems: 4, coveredItemsSource: "deepseek-session-log", compactionId: "cmp-ds-2" }, at(10, 53, 5)),
    ]);
    const noToken = noTokenPanel.querySelector(".crew-explain-card[data-engine='deepseek']") as HTMLElement;
    expect(within(noToken).getByText("4 history items")).toBeInTheDocument();
    expect(within(noToken).getByText("Covered tokens")).toBeInTheDocument();
    expect(within(noToken).getByText("Not forwarded over ACP")).toBeInTheDocument();
    expect(within(noToken).getByText("no estimate in this DSH local session-log row")).toBeInTheDocument();
    expect(within(noToken).queryByText("Not reported by this provider")).toBeNull();
    expect(within(noToken).queryByText(/~\d/)).toBeNull();
    expect(within(noToken).getByText("Counts read from local session log; no covered token estimate is available.")).toBeInTheDocument();
    expect(within(noToken).queryByText(/covered tokens are estimated/i)).toBeNull();
  });

  it("DeepSeek: reported non-estimated tokens say reported in the footer rather than estimated", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 53, 0)),
      custom(2, "context.compacted", {
        trigger: "auto", coveredItems: 6, coveredItemsSource: "deepseek-session-log", coveredTokens: 3200, coveredTokensEstimated: false,
      }, at(10, 53, 15)),
    ]);
    const card = panel.querySelector(".crew-explain-card[data-engine='deepseek']") as HTMLElement;
    expect(within(card).getByText("3,200 tokens")).toBeInTheDocument();
    expect(within(card).getByText("reported by DSH local session log")).toBeInTheDocument();
    expect(within(card).getByText("Counts read from local session log; covered tokens are reported.")).toBeInTheDocument();
    expect(within(card).queryByText(/covered tokens are estimated/i)).toBeNull();
  });

  it("DeepSeek: rows without local-log counts say not forwarded over ACP, never provider-none", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 54, 50)),
      custom(2, "context.compacted", { trigger: "auto", coveredItemsSource: "deepseek-session-log" }, at(10, 55, 5)),
    ]);
    const card = panel.querySelector(".crew-explain-card[data-engine='deepseek']") as HTMLElement;
    expect(within(card).getAllByText("Not forwarded over ACP")).toHaveLength(2);
    expect(within(card).getByText("counts live in DSH's local session log")).toBeInTheDocument();
    expect(within(card).getByText("no estimate in this DSH local session-log row")).toBeInTheDocument();
    expect(within(card).queryByText("Not reported by this provider")).toBeNull();
    expect(within(card).getByText("Covered tokens")).toBeInTheDocument();
    expect(within(card).queryByText(/\d+ history items|\d+ tokens/)).toBeNull();
    expect(within(card).getByText("Counts live in DSH's local session log; no covered token estimate is available.")).toBeInTheDocument();
    expect(within(card).queryByText(/covered tokens are estimated/i)).toBeNull();
  });

  it("Claude/Codex/ACP provider-none rows keep Not reported by this provider", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "manual" }, at(10, 56, 50)),
      custom(2, "context.compacted", { trigger: "manual", beforeTokens: 120000, afterTokens: 4500 }, at(10, 57, 5)),
    ]);
    const claude = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(claude).not.toHaveAttribute("data-engine");
    expect(within(claude).getByText("Conversation compacted · 120,000 → 4,500 tokens")).toBeInTheDocument();
    expect(within(claude).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(claude).queryByText("Covered tokens")).toBeNull();
    expect(within(claude).queryByText(/covered tokens/i)).toBeNull();
    cleanup();

    const codexPanel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 58, 50)),
      custom(2, "context.compacted", { trigger: "auto" }, at(10, 59, 5)),
    ]);
    const codex = codexPanel.querySelector(".crew-explain-card") as HTMLElement;
    expect(within(codex).getByText("Conversation compacted")).toBeInTheDocument();
    expect(within(codex).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(codex).getAllByText("Unavailable")).toHaveLength(2);
    expect(within(codex).queryByText(/\d+ tokens/)).toBeNull();
  });

  it("replay/no-source rows keep the existing generic card and never present replay tokens as live provider counts", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", { trigger: "auto" }, at(10, 27, 30)),
      custom(2, "context.compacted", { beforeTokens: 18100, afterTokens: 10420, coveredItems: 3, coveredTokens: 8806, summary: "safe summary text" }, at(10, 27, 38)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(card).not.toHaveAttribute("data-engine");
    expect(within(card).getByText("Conversation compacted · 18,100 → 10,420 tokens")).toBeInTheDocument();
    expect(within(card).getByText("3 history items")).toBeInTheDocument();
    expect(within(card).queryByText("Covered tokens")).toBeNull();
    expect(within(card).queryByText(/8,806/)).toBeNull();
  });

  it("missing optional fields degrade gracefully: no counts or times invented", async () => {
    const panel = await openCompaction([
      custom(1, "context.compacting", {}, at(10, 30)),
      custom(2, "context.compacted", {}, at(10, 31)),
    ]);
    const card = panel.querySelector(".crew-explain-card") as HTMLElement;
    expect(within(card).getByText("Conversation compacted")).toBeInTheDocument();
    expect(within(card).getByText("Affected history items: Not reported by this provider.")).toBeInTheDocument();
    expect(within(card).getByText("Unavailable · the event carries no safe preview")).toBeInTheDocument();
    expect(within(card).getAllByText("Unavailable")).toHaveLength(2);
    expect(within(card).queryByText(/0 history items/)).toBeNull();
  });
});
