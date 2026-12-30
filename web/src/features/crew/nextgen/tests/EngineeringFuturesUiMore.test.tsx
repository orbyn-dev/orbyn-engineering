import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import type { CrewRealityRun } from "../../../../generated/CrewRealityRun";
import type { CrewWorkspacesState } from "../../../../generated/CrewWorkspacesState";
import type { IntentDebugReport } from "../../../../generated/IntentDebugReport";
import type { RealityComplexityReport } from "../../../../generated/RealityComplexityReport";
import type { TimeMachineReplayResponse } from "../../../../generated/TimeMachineReplayResponse";
import { RealityCompareCard } from "../RealityCompareCard";
import { RealityRecords } from "../RealityRecord";
import { WorkspacesCard } from "../WorkspacesCard";
import { ComplexityReductionPanel, IntentDebuggerPanel, TimeMachinePanel } from "../futures";

afterEach(() => { vi.restoreAllMocks(); });

const TS = "2026-12-29T10:00:00Z";
const sampleRun: CrewRealityRun = {
  id: "real-1", projectId: "p1", title: "Cache refactor", requirement: "Reduce decision points",
  baseRevision: "a41c9e2", fixtureDigest: "sha256:fix", criteria: { requireOfflineCompatible: false, requireAccessibilityPassed: false },
  timeBudgetSecs: 600, spendBudgetCents: 0, status: "compared", tradeOffSummary: "", createdBy: "person", createdAt: TS, updatedAt: TS,
  candidates: [
    { id: "c1", runId: "real-1", projectId: "p1", label: "Shared helper", worktreeBranch: "reality/helper", status: "passed", functionalPassed: true, existingTestsPassed: true, migrationCompatible: true, securityPassed: true, metrics: {}, createdAt: TS, updatedAt: TS },
    { id: "c2", runId: "real-1", projectId: "p1", label: "Shortcut", worktreeBranch: "reality/shortcut", status: "failed", functionalPassed: true, existingTestsPassed: true, migrationCompatible: true, securityPassed: true, metrics: {}, createdAt: TS, updatedAt: TS },
  ],
};

describe("Engineering Futures UI — Intent Debugger, Complexity Reduction, and Time Machine", () => {
  it("renders IntentDebuggerPanel with empty-body discovery, autoDiscoveredSources, Unknown callout, and humanAmendmentRequired", async () => {
    const user = userEvent.setup();
    const onAmend = vi.fn();
    let resolveReq!: (v: IntentDebugReport) => void;
    let rejectNext = true;
    const unknownReport: IntentDebugReport = {
      decisionId: "dec-007", revision: "a41c9e2", rationaleStatus: "unknown", rationaleSummary: "", verdict: "Blocked",
      removalAssessment: "uncertainMissingEvidence", humanAmendmentRequired: true, provenanceCitations: [],
      autoDiscoveredSources: ["git:log@a41c9e2", "checks:offline_sync"],
      premiseVerdicts: [
        { premiseId: "p-1", status: "holds", epistemic: "documentedFact", reason: "ADR-014 §3", citation: { revision: "a41c9e2", reference: "ADR-014 §3", excerpt: "Keep explicit" } },
        { premiseId: "p-2", status: "unknown", epistemic: "hypothesis", reason: "Awaiting measurement" },
      ],
      remainingObligations: [{ consumerId: "offline_sync", status: "blocking", epistemic: "measuredObservation", checkId: "chk-offline-02", failingModes: ["disconnectedOffline"], reason: "Cold start requires cache" }],
      unknownConsumers: [{ consumerId: "export_batch", status: "unknownUnverified", epistemic: "unknown", failingModes: [], reason: "Unobserved tolerance" }],
    };
    const req = vi.spyOn(client, "request").mockImplementation((_m, _p) => {
      if (rejectNext) { rejectNext = false; return Promise.reject(new Error("Intent trace unavailable")); }
      return new Promise((resolve) => { resolveReq = resolve; });
    });

    render(<IntentDebuggerPanel projectId="p1" decisionId="dec-007" onRequestAmend={onAmend} />);
    await user.click(screen.getByRole("button", { name: "Run intent debug" }));
    expect(req).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/decisions/dec-007/intent-debug", {});
    expect(await screen.findByRole("alert")).toHaveTextContent("Intent trace unavailable");

    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(screen.getByRole("heading", { name: /Architectural intent debugger/ }).closest("section")).toHaveAttribute("aria-busy", "true");
    await act(async () => { resolveReq(unknownReport); });

    expect(await screen.findByText(/Unknown — citation missing \(never inferred from code\)/)).toBeVisible();
    expect(screen.getByText("Human amendment required (Person-only)")).toBeVisible();
    expect(screen.getByText("Auto-discovered sources: 2")).toBeVisible();
    expect(screen.getByText("git:log@a41c9e2")).toBeVisible();
    expect(screen.getByText("DocumentedFact")).toBeVisible();
    expect(screen.getByText("offline_sync")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Amend decision (Person-only)" }));
    expect(onAmend).toHaveBeenCalledWith("dec-007");
  });

  it("renders ComplexityReductionPanel with tri-state PropertyVerdict, unknownProperties, inconclusiveMissingEvidence, and timeoutBudgetExceeded", async () => {
    const user = userEvent.setup();
    const report: RealityComplexityReport = {
      runId: "real-1", baselineDecisionPoints: 24, recommendedCandidate: "c1", humanAdoptionRequired: true,
      summary: "Shared helper reduces decision points by 29% while preserving cancellation.",
      candidates: [
        { candidateId: "c1", label: "Shared helper", worktreeBranch: "reality/helper", totalDecisionPoints: 17, primaryDecisionPoints: 12, helperDecisionPoints: 5, maxNestingDepth: 2, nonBlankLines: 80, reductionPermille: 292, addedDependencies: [], checksPreserved: true, unknownProperties: [], functionalVerdict: "passed", cancellationVerdict: "passed", coverageVerdict: "passed", performanceVerdict: "passed", outcome: "recommended_for_human_adoption", rejectionReasons: [], rationale: "All checks preserved" },
        { candidateId: "c2", label: "Shortcut", worktreeBranch: "reality/shortcut", totalDecisionPoints: 11, primaryDecisionPoints: 11, helperDecisionPoints: 0, maxNestingDepth: 2, nonBlankLines: 40, reductionPermille: 542, addedDependencies: ["extra-pkg"], checksPreserved: false, unknownProperties: [], functionalVerdict: "passed", cancellationVerdict: "failed", coverageVerdict: "passed", performanceVerdict: "failed", outcome: "rejected", rejectionReasons: ["Cancellation dropped", "timeoutBudgetExceeded"], rationale: "Ignored AbortSignal" },
        { candidateId: "c3", label: "Unmeasured", worktreeBranch: "reality/unmeasured", totalDecisionPoints: 28, primaryDecisionPoints: 25, helperDecisionPoints: 3, maxNestingDepth: 3, nonBlankLines: 90, reductionPermille: -150, addedDependencies: [], checksPreserved: false, unknownProperties: ["cancellation", "coverage"], functionalVerdict: "passed", cancellationVerdict: "unknown", coverageVerdict: "unknown", performanceVerdict: "passed", outcome: "inconclusive_missing_evidence", rejectionReasons: [], rationale: "Coverage incomplete" },
      ],
    };
    const req = vi.spyOn(client, "request").mockResolvedValue(report);
    const { container } = render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [sampleRun] }} write={vi.fn()} busy={false} />);
    await user.clear(screen.getByLabelText("Min decision reduction (%)"));
    await user.type(screen.getByLabelText("Min decision reduction (%)"), "0");
    await user.click(screen.getByRole("button", { name: "Evaluate complexity" }));
    await waitFor(() => expect(req).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality/real-1/complexity", { minDecisionReductionPct: 0, candidateBranches: ["reality/helper", "reality/shortcut"] }));

    expect(await screen.findByText(/17 \(-29\.2%, primary 12 \+ 5 helper pts\)/)).toBeVisible();
    expect(screen.getByText(/28 \(\+15%, primary 25 \+ 3 helper pts\)/)).toBeVisible();
    expect(screen.getByText("Inconclusive · Missing evidence")).toBeVisible();
    expect(screen.getByText(/Unknown \/ Inconclusive — missing or unverified evidence/)).toBeVisible();
    expect(screen.getByText("cancellation, coverage")).toBeVisible();
    expect(screen.getAllByText("Unknown").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText(/Cancellation dropped; timeoutBudgetExceeded/)).toBeVisible();
    expect(container.textContent).not.toMatch(/AI recommended|Best pick|Auto-selected winner|AI preference/i);

    render(<RealityCompareCard run={sampleRun} complexityReport={report} />);
    expect(screen.getAllByText("Owner review required · Never auto-adopted").length).toBeGreaterThanOrEqual(2);

    let rejectComplexity!: (e: Error) => void;
    vi.spyOn(client, "request").mockImplementation(() => new Promise((_r, reject) => { rejectComplexity = reject; }));
    render(<ComplexityReductionPanel projectId="p1" run={sampleRun} />);
    await user.click(screen.getAllByRole("button", { name: "Evaluate complexity" })[1]!);
    await user.click(screen.getByRole("button", { name: "Cancel evaluation" }));
    expect(screen.getByText("Complexity evaluation cancelled")).toBeVisible();
    await user.click(screen.getAllByRole("button", { name: "Evaluate complexity" })[1]!);
    await act(async () => { rejectComplexity(new Error("Complexity service offline")); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Complexity service offline");
  });

  it("renders TimeMachinePanel with verifyProfile, gitReplayOk, build/test status, behaviorallyVerified, and unresolvedDependencies", async () => {
    const user = userEvent.setup();
    const conflictResponse: TimeMachineReplayResponse = {
      status: "stoppedIncompatible", targetCommit: "a19f02d", sourceRepoUntouched: true,
      gitReplayOk: false, buildStatus: "passed", testStatus: "notRun", behaviorallyVerified: false,
      gitReplayedCapabilities: ["Search index (c4019ab)"], preservedIndependentFeatures: ["Prefs save (d88a21e)"],
      survivingCapabilities: ["Search index (c4019ab)", "Prefs save (d88a21e)"], survivingTreePaths: ["src/search.ts", "src/prefs.ts"],
      unresolvedDependencies: ["src/export/cache.ts::legacyCache"], verificationCommands: ["npm test"],
      steps: [
        { commitId: "c4019ab", capabilityId: "Search index", status: "replayedClean", gitReplayOk: true, buildStatus: "passed", testStatus: "notRun", behaviorallyVerified: false },
        { commitId: "b7e310c", capabilityId: "Export cache", status: "incompatibleConflict", gitReplayOk: false, buildStatus: "notRun", testStatus: "notRun", behaviorallyVerified: false },
      ],
      firstIncompatibleCommit: { commitId: "b7e310c", capabilityId: "Export cache", conflictingPaths: ["src/export/cache.ts"], missingSymbols: ["legacyCache"] },
      conflictFiles: ["src/export/cache.ts"],
      dependencyTrace: [{ fromCommit: "a19f02d", toCommit: "b7e310c", reason: "Export depends on removed cache", sharedPaths: ["src/export/cache.ts"], sharedSymbols: ["exportCsv"] }],
      directRevertComparison: { clean: false, conflictFiles: ["src/export/cache.ts"], preservedOverDirectRevert: ["Search index", "Prefs save"], lostCapabilities: ["Search index", "Prefs save"] },
    };
    const req = vi.spyOn(client, "request").mockResolvedValue(conflictResponse)
      .mockImplementationOnce(() => new Promise(() => {}));
    render(<WorkspacesCard state={{ projectId: "p1", workspaces: [], grants: [], takeovers: [] } satisfies CrewWorkspacesState} />);
    await user.selectOptions(screen.getByLabelText("Verify profile"), "nodeTest");
    await user.type(screen.getByLabelText("Target commit"), "a19f02d");
    await user.click(screen.getByRole("button", { name: "Run bounded replay" }));

    await user.click(screen.getByRole("button", { name: "Stop waiting" }));
    expect(req.mock.calls.at(-1)?.[3]?.aborted).toBe(true);
    expect(screen.getByText(/The replay may still be running/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Run bounded replay" }));
    await waitFor(() => expect(req).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/time-machine/replay", expect.objectContaining({ targetCommit: "a19f02d", verifyProfile: "nodeTest" }), expect.any(AbortSignal)));
    expect(await screen.findByText(/Halted at firstIncompatibleCommit/)).toBeVisible();
    expect(screen.getByText("Git replay: Conflict / Halted")).toBeVisible();
    expect(screen.getByText("Not behaviorally verified (Git replay only)")).toBeVisible();
    expect(screen.getByText("src/export/cache.ts::legacyCache")).toBeVisible();
    expect(screen.getByText(/Prefs save \(d88a21e\)/)).toBeVisible();
    expect(screen.getByLabelText("Redacted conflict files")).toHaveTextContent("CONFLICT (read-only · secrets redacted): src/export/cache.ts");

    let rejectReplay!: (e: Error) => void;
    vi.spyOn(client, "request").mockImplementation(() => new Promise((_r, reject) => { rejectReplay = reject; }));
    render(<TimeMachinePanel projectId="p1" />);
    await user.type(screen.getAllByLabelText("Target commit")[1]!, "deadbeef");
    await user.click(screen.getAllByRole("button", { name: "Run bounded replay" })[1]!);
    await act(async () => { rejectReplay(new Error("Replay stopped — workspace cleaned")); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Replay stopped — workspace cleaned");
  });
});
