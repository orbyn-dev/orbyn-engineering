import { render, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import { RealityCompareCard, ReturnBriefingCard, hasBriefingContent } from "./index";

const TS = "2026-12-14T06:00:00Z";
const sampleBriefing: CrewReturnBriefing = {
  projectId: "p1", verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], pausedCheckpoints: [],
  discoveredRegressions: [], recommendedNextActions: [],
  routines: [{ id: "rt-1", projectId: "p1", name: "Deploy staging preview", triggerKind: "ci_failure", actionKind: "prepare_linked_pr", requiresApproval: true, enabled: true, createdBy: "person", createdAt: TS, updatedAt: TS }],
  pausedRoutineReceipts: [{ routineId: "rt-1", projectId: "p1", sourceRevision: "rev-1", hopCount: 0, status: "paused_for_approval", recordedAt: TS }],
  generatedAt: TS,
};
const sampleRealityRun: CrewRealityRun = {
  id: "real-1", projectId: "p1", title: "Index comparison", requirement: "Search under 50ms", baseRevision: "base-1", fixtureDigest: "fixture-1",
  criteria: { requireOfflineCompatible: true, requireAccessibilityPassed: true, maxLatencyP95Ms: 50, maxMemoryPeakMb: 200 },
  timeBudgetSecs: 600, spendBudgetCents: 200, status: "inconclusive", tradeOffSummary: "", createdBy: "person", createdAt: TS, updatedAt: TS,
  candidates: ["a", "b"].map((id) => ({
    id: "cand-"+id, runId: "real-1", projectId: "p1", label: "Candidate "+id, worktreeBranch: "reality/"+id,
    status: "passed", functionalPassed: true, existingTestsPassed: true, latencyP95Ms: 42, memoryPeakMb: 148,
    migrationCompatible: true, offlineCompatible: true, accessibilityPassed: true, securityPassed: true, metrics: {}, createdAt: TS, updatedAt: TS,
  })),
};

  it("shows no paused banner for an enabled approval routine without a paused receipt", () => {
    render(<ReturnBriefingCard briefing={{ ...sampleBriefing, pausedRoutineReceipts: [] }} />);
    expect(screen.queryByText("Routine chain paused · Approval needed")).toBeNull();
    expect(hasBriefingContent({ ...sampleBriefing, pausedRoutineReceipts: [], verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], pausedCheckpoints: [], discoveredRegressions: [], recommendedNextActions: [] })).toBe(false);
  });

  it("renders unmeasured optional gates as N/A without a red Fail hard-gate score", () => {
    const run: CrewRealityRun = {
      ...sampleRealityRun,
      criteria: { requireOfflineCompatible: false, requireAccessibilityPassed: false },
      candidates: sampleRealityRun.candidates.map((candidate) => ({
        ...candidate,
        offlineCompatible: undefined,
        accessibilityPassed: undefined,
      })),
    };
    render(<RealityCompareCard run={run} />);
    const table = screen.getByRole("table", { name: "Candidate comparison matrix" });
    expect(within(table).getAllByText("Pass · 4/4")).toHaveLength(2);
    expect(within(table).getAllByText("N/A")).toHaveLength(4);
    expect(within(table).queryByText("Fail")).toBeNull();
  });
