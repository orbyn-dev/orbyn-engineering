// DEVELOPMENT ONLY. Round-20 Explain → Compaction provider rows: OpenCode (no counts + summarize-call usage),
// Pi (derived retained-branch items), DeepSeek (exact local-session-log items + estimated tokens), and a prune row.
// Pre-routes the w-trace-replay-1 worker log on the crew-goals t-done session; no mock scenario change needed.
import { click } from "./crewSessionFrames.mjs";

const workerEvent = (seq, hour, minute, value) => ({
  seq, thread_id: "w-trace-replay-1", run_id: "run-trace-replay-1", ts: new Date(2026, 11, 16, hour, minute, 0).toISOString(),
  event: { type: "CUSTOM", name: "context.compacted", value },
});
const compactionEvents = [
  workerEvent(1, 10, 8, {"trigger":"auto","summary":"OpenCode compaction summary","summarizationModel":"opencode/big-pickle","summarizationTokens":{"input":900,"output":120},"summarizationCostUsd":0.0042}),
  workerEvent(2, 10, 26, {"trigger":"manual","beforeTokens":1901,"afterTokens":1890,"coveredItems":8,"coveredItemsSource":"derived","summary":"Pi retained-branch note"}),
  workerEvent(3, 10, 48, {"trigger":"auto","coveredItems":9,"coveredItemsSource":"deepseek-session-log","coveredTokens":4210,"coveredTokensEstimated":true,"coveredTokensSource":"dsh-shadow-price","compactionId":"cmp-ds-1"}),
  workerEvent(4, 10, 50, {"trigger":"auto","coveredItems":1,"coveredItemsSource":"deepseek-session-log","coveredTokens":210,"coveredTokensEstimated":true,"coveredTokensSource":"dsh-shadow-price","prune":true}),
];
const workerCompactionEventsRoute = { route: "**/api/threads/w-trace-replay-1/events*", events: compactionEvents };
const openWorkerCompaction = [
  click("button", "Session panel"),
  click("button", "Builder · Working", { prefix: true }),
  click("button", "Explain execution", { prefix: true }),
  click("tab", "Compaction"),
];
const frame = (scrollTop) => ({
  route: "#/threads/t-done",
  scenario: "crew-goals",
  pre: [workerCompactionEventsRoute],
  steps: [...openWorkerCompaction, { do: "scroll", selector: ".crew-explain-panel", top: scrollTop }],
  wait: 1800,
});

export const crewCompactionFrames = {
  // crew-compaction: OpenCode (no covered counts + summarize-call usage) in Explain → Compaction.
  "crew-compaction": frame(0),
  // crew-compaction-pi: Pi derived items, covered tokens not reported, firstKeptEntryId basis.
  "crew-compaction-pi": frame(360),
  // crew-compaction-deepseek: DeepSeek exact items + estimated tokens + local-session-log provenance.
  "crew-compaction-deepseek": frame(680),
  // crew-compaction-prune: DeepSeek prune row (Tool results pruned, no summary cell) + closing note.
  "crew-compaction-prune": frame(1020),
};
