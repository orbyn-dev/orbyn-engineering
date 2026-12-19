// Order 5 S4 (Order 4 G): task run-proof rows for Activity and Return Briefing.
//
// Client-only view over S3's proofSummary: no new backend, no ledger, no verify claim. The rows
// only link to the existing Run-page proof detail; green is never claimed here because Activity
// and Return Briefing do not run the explicit device Verify. Stale/Unknown/Not recorded are
// never shown as Fresh; the local incomplete report is deferred (owner D2).
//
// A fresh receipt is only a pass claim when proofSummary says the checks passed. A fresh receipt
// that failed or recorded no checks is not labelled Verified outcomes and gets no blue Fresh pill.
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import { routeHref } from "../../../../product/state/route";
import type { BotRole } from "../../bot-faces";
import { inferCanonicalBotRole } from "../crewFormat";
import { proofSummary } from "../../runpage/proof/proofSummary";
import { isHead, sameHead, shortHead } from "../../runpage/stale";

export type ProofRowState = "fresh" | "stale" | "unknown" | "not-recorded";
export type ProofPassClaim = "passed" | "failed" | "no-checks" | "not-passed";
export type ProofPillTone = "fresh" | "failed" | "not-passed" | "stale" | "unknown" | "not-recorded";
export type ProofBriefingLabel =
  | "Verified outcomes"
  | "Failed receipt"
  | "No checks recorded"
  | "Not passed"
  | "Stale receipt"
  | "Proof unknown"
  | "Not recorded";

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
  /** Worker face role from the fetched task detail's owner member; custom when unknown. */
  botRole?: BotRole;
  pullNumber: number;
  /** Stable Run-page Run-tab target; the S3 RunProofDetail lives there. */
  href: string;
  state: ProofRowState;
  statusLabel: "Fresh" | "Failed" | "No checks recorded" | "Not passed" | "Stale" | "Unknown" | "Not recorded";
  /** `Historical` accompanies a stale receipt; never a green or Verified label. */
  historical: boolean;
  /** The current pass claim for a fresh receipt; non-fresh rows carry no current pass claim. */
  claimPassed: boolean;
  claimFailed: boolean;
  passClaim: ProofPassClaim;
  pillTone: ProofPillTone;
  checksText: string;
  /** Activity row: `Proof · <task>` + meta. */
  title: string;
  activityMeta: string;
  /** Return Briefing task-receipt row label/meta/action (design 642.5/643). */
  briefingLabel: ProofBriefingLabel;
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
    // A channel bot's active_task_id clears when its turn ends, so the fetched task detail's
    // owner member (worker-<hash>, reviewer-<hash>, ...) is the durable source of the face role.
    const botRole = inferCanonicalBotRole(detail.row.owner, "custom");
    const summary = proofSummary({ detail, run, gates: candidate.gates ?? null, currentHead: candidate.currentHead ?? null, verify: null });
    const rawReceipt = run.pull?.proof?.head ?? run.pull?.head ?? run.pull?.commit ?? run.commit ?? null;
    const receiptHead = isHead(rawReceipt) ? rawReceipt : null;
    const currentHead = isHead(candidate.currentHead) ? candidate.currentHead : null;
    const laneCount = Array.isArray(detail.lanes) ? detail.lanes.length : 0;
    const reviewerLanes = laneCount > 0 ? `${laneCount} reviewer ${laneCount === 1 ? "lane" : "lanes"}` : null;
    const checksText = summary.checksText;
    const taskName = clean(summary.taskName, 120) || "this task";
    const href = runProofHref(projectId, pullNumber);
    const base = {
      id: `proof:${taskId}`,
      taskId,
      botRole,
      pullNumber,
      href,
      title: `Proof · ${taskName}`,
      checksText,
    };
    if (receiptHead === null) {
      rows.push({
        ...base,
        state: "not-recorded",
        statusLabel: "Not recorded",
        historical: false,
        claimPassed: false,
        claimFailed: false,
        passClaim: "not-passed",
        pillTone: "not-recorded",
        activityMeta: "Not recorded · no run proof or commit recorded",
        briefingLabel: "Not recorded",
        briefingMeta: "Not recorded · no run proof or commit recorded",
        briefingAction: "Open proof",
      });
      continue;
    }
    if (currentHead === null) {
      rows.push({
        ...base,
        state: "unknown",
        statusLabel: "Unknown",
        historical: false,
        claimPassed: false,
        claimFailed: false,
        passClaim: "not-passed",
        pillTone: "unknown",
        activityMeta: `Current head Unknown; not shown as Fresh · ${checksText}`,
        briefingLabel: "Proof unknown",
        briefingMeta: `Current head Unknown; not shown as Fresh · ${checksText}`,
        briefingAction: "Open proof",
      });
      continue;
    }
    const now = shortHead(currentHead);
    if (sameHead(receiptHead, currentHead)) {
      // Only a passing fresh receipt is a pass claim. Failed / zero-check receipts stay
      // fresh in head terms but are labelled and toned as not-a-pass.
      const passClaim: ProofPassClaim = summary.claimPassed
        ? "passed"
        : summary.claimFailed
          ? "failed"
          : summary.totalChecks === 0
            ? "no-checks"
            : "not-passed";
      const failureWord = passClaim === "failed" ? "Failed" : passClaim === "no-checks" ? null : "Not passed";
      const statusLabel = passClaim === "passed"
        ? "Fresh"
        : passClaim === "failed"
          ? "Failed"
          : passClaim === "no-checks"
            ? "No checks recorded"
            : "Not passed";
      const briefingLabel: ProofBriefingLabel = passClaim === "passed"
        ? "Verified outcomes"
        : passClaim === "failed"
          ? "Failed receipt"
          : passClaim === "no-checks"
            ? "No checks recorded"
            : "Not passed";
      const metaTail = passClaim === "passed" ? ["Fresh", reviewerLanes] : failureWord ? [failureWord] : [];
      const briefingTail = passClaim === "passed" ? ["Fresh"] : failureWord ? [failureWord] : [];
      rows.push({
        ...base,
        state: "fresh",
        statusLabel,
        historical: false,
        claimPassed: passClaim === "passed",
        claimFailed: passClaim === "failed",
        passClaim,
        pillTone: passClaim === "passed" ? "fresh" : passClaim === "failed" ? "failed" : "not-passed",
        activityMeta: [checksText, `current head ${now}`, ...metaTail].filter(Boolean).join(" · "),
        briefingLabel,
        briefingMeta: [checksText, `current head ${now}`, ...briefingTail].filter(Boolean).join(" · "),
        briefingAction: "Open proof",
      });
      continue;
    }
    const receipt = shortHead(receiptHead);
    rows.push({
      ...base,
      state: "stale",
      statusLabel: "Stale",
      historical: true,
      claimPassed: false,
      claimFailed: false,
      passClaim: "not-passed",
      pillTone: "stale",
      activityMeta: `Stale · ${checksText} covers ${receipt}; current head ${now}`,
      briefingLabel: "Stale receipt",
      // The label already says Stale receipt; the briefing meta starts with what the receipt covers.
      briefingMeta: `${checksText} covers ${receipt}; current head ${now}`,
      briefingAction: "Open proof",
    });
  }
  // Fresh receipts first, then stale/historical, unknown and not-recorded; stable within a state.
  const rank: Record<ProofRowState, number> = { fresh: 0, stale: 1, unknown: 2, "not-recorded": 3 };
  return rows.sort((a, b) => rank[a.state] - rank[b.state]);
}
