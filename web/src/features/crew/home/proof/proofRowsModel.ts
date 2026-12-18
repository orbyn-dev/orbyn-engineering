// Order 5 S4 (Order 4 G): task run-proof rows for Activity and Return Briefing.
//
// Client-only view over S3's proofSummary: no new backend, no ledger, no verify claim. The rows
// only link to the existing Run-page proof detail; green is never claimed here because Activity
// and Return Briefing do not run the explicit device Verify. Stale/Unknown/Not recorded are
// never shown as Fresh; the local incomplete report is deferred (owner D2).
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import { routeHref } from "../../../../product/state/route";
import { proofSummary } from "../../runpage/proof/proofSummary";
import { isHead, sameHead, shortHead } from "../../runpage/stale";

export type ProofRowState = "fresh" | "stale" | "unknown" | "not-recorded";

/** What one existing task read contributes to its proof row. */
export interface ProofCandidate {
  run: FlowRunPage;
  detail: FlowTaskDetail;
  gates?: FlowTaskGates | null;
  /** The pull request's current head, when that read answered; null/undefined when unread -> Unknown. */
  currentHead: string | null | undefined;
}

export interface ProofRow {
  id: string;
  taskId: string;
  pullNumber: number;
  /** Stable Run-page Run-tab target; the S3 RunProofDetail lives there. */
  href: string;
  state: ProofRowState;
  statusLabel: "Fresh" | "Stale" | "Unknown" | "Not recorded";
  /** `Historical` accompanies a stale receipt; never a green or Verified label. */
  historical: boolean;
  claimFailed: boolean;
  checksText: string;
  /** Activity row: `Proof · <task>` + meta. */
  title: string;
  activityMeta: string;
  /** Return Briefing task-receipt row label/meta/action (design 642.5/643). */
  briefingLabel: "Verified outcomes" | "Stale receipt" | "Proof unknown" | "Not recorded";
  briefingMeta: string;
  /** Both fresh and stale task receipts open the Run proof detail; design's `Evidence` is replaced so nobody expects the old bot-thread EvidenceButton. */
  briefingAction: "Open proof";
}

/** One shared target for Activity and Return Briefing; no PR number -> no target (never invent one). */
export function runProofHref(projectId: string, pullNumber: number): string {
  return routeHref({ name: "pulls", project: projectId, number: pullNumber, run: true });
}

const clean = (value: string | null | undefined, max: number): string =>
  Array.from(value ?? "")
    .map((char) => { const code = char.charCodeAt(0); return code < 32 || code === 127 ? " " : char; })
    .join("")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, max);

export function buildProofRows(projectId: string, candidates: readonly ProofCandidate[]): ProofRow[] {
  const rows: ProofRow[] = [];
  const seen = new Set<string>();
  for (const candidate of candidates) {
    const taskId = clean(candidate.detail.row.id, 200);
    const pullNumber = candidate.run.pull?.number;
    if (!taskId || typeof pullNumber !== "number" || !Number.isInteger(pullNumber) || pullNumber <= 0 || seen.has(taskId)) continue;
    seen.add(taskId);
    const run = candidate.run;
    const detail = candidate.detail;
    const summary = proofSummary({ detail, run, gates: candidate.gates ?? null, currentHead: candidate.currentHead ?? null, verify: null });
    const rawReceipt = run.pull?.proof?.head ?? run.pull?.head ?? run.pull?.commit ?? run.commit ?? null;
    const receiptHead = isHead(rawReceipt) ? rawReceipt : null;
    const currentHead = isHead(candidate.currentHead) ? candidate.currentHead : null;
    const laneCount = Array.isArray(detail.lanes) ? detail.lanes.length : 0;
    const reviewerLanes = laneCount > 0 ? `${laneCount} reviewer ${laneCount === 1 ? "lane" : "lanes"}` : null;
    const checksText = summary.checksText;
    const taskName = clean(summary.taskName, 120) || "this task";
    const href = runProofHref(projectId, pullNumber);
    const common = {
      id: `proof:${taskId}`,
      taskId,
      pullNumber,
      href,
      title: `Proof · ${taskName}`,
      claimFailed: summary.claimFailed,
      checksText,
      historical: false,
    };
    if (receiptHead === null) {
      rows.push({
        ...common,
        state: "not-recorded",
        statusLabel: "Not recorded",
        activityMeta: "Not recorded · no run proof or commit recorded",
        briefingLabel: "Not recorded",
        briefingMeta: "Not recorded · no run proof or commit recorded",
        briefingAction: "Open proof",
      });
      continue;
    }
    if (currentHead === null) {
      rows.push({
        ...common,
        state: "unknown",
        statusLabel: "Unknown",
        activityMeta: `Current head Unknown; not shown as Fresh · ${checksText}`,
        briefingLabel: "Proof unknown",
        briefingMeta: `Current head Unknown; not shown as Fresh · ${checksText}`,
        briefingAction: "Open proof",
      });
      continue;
    }
    if (sameHead(receiptHead, currentHead)) {
      const now = shortHead(currentHead);
      rows.push({
        ...common,
        state: "fresh",
        statusLabel: "Fresh",
        activityMeta: [checksText, `current head ${now}`, "Fresh", reviewerLanes].filter(Boolean).join(" · "),
        briefingLabel: "Verified outcomes",
        briefingMeta: [checksText, `current head ${now}`, "Fresh"].filter(Boolean).join(" · "),
        briefingAction: "Open proof",
      });
      continue;
    }
    const now = shortHead(currentHead);
    const receipt = shortHead(receiptHead);
    rows.push({
      ...common,
      state: "stale",
      statusLabel: "Stale",
      historical: true,
      activityMeta: `Stale · ${checksText} covers ${receipt}; current head ${now}`,
      briefingLabel: "Stale receipt",
      briefingMeta: `Stale · ${checksText} covers ${receipt}; current head ${now}`,
      briefingAction: "Open proof",
    });
  }
  // Fresh receipts first, then stale/historical, unknown and not-recorded; stable within a state.
  const rank: Record<ProofRowState, number> = { fresh: 0, stale: 1, unknown: 2, "not-recorded": 3 };
  return rows.sort((a, b) => rank[a.state] - rank[b.state]);
}
