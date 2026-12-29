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
import {
  ComplexityReductionPanel,
  IntentDebuggerPanel,
  TimeMachinePanel,
} from "../futures";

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
  it("renders IntentDebuggerPanel with Unknown citation callout, epistemic chips, obligations, Person-only amend, loading, and error", async () => {
    const user = userEvent.setup();
    const onAmend = vi.fn();
    let resolveReq!: (v: IntentDebugReport) => void;
    let rejectNext = true;
    const unknownReport: IntentDebugReport = {
      decisionId: "dec-007", revision: "a41c9e2", rationaleStatus: "unknown", rationaleSummary: "", verdict: "Blocked",
      removalAssessment: "uncertainMissingEvidence", humanAmendmentRequired: true, provenanceCitations: [],
      premiseVerdicts: [
        { premiseId: "p-1", status: "holds", epistemic: "documentedFact", reason: "ADR-014 §3", citation: { revision: "a41c9e2", reference: "ADR-014 §3", excerpt: "Keep explicit" } },
        { premiseId: "p-2", status: "unknown", epistemic: "hypothesis", reason: "Awaiting measurement" },
      ],
      remainingObligations: [
        { consumerId: "offline_sync", status: "blocking", epistemic: "measuredObservation", checkId: "chk-offline-02", failingModes: ["disconnectedOffline"], reason: "Cold start requires cache" },
      ],
      unknownConsumers: [
        { consumerId: "export_batch", status: "unknownUnverified", epistemic: "unknown", failingModes: [], reason: "Unobserved tolerance" },
      ],
    };
    vi.spyOn(client, "request").mockImplementation((_m, _p) => {
      if (rejectNext) { rejectNext = false; return Promise.reject(new Error("Intent trace unavailable")); }
      return new Promise((resolve) => { resolveReq = resolve; });
    });

    render(<IntentDebuggerPanel projectId="p1" decisionId="dec-007" onRequestAmend={onAmend} />);
    expect(screen.getByText("Read-only analysis · Human amendment required")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Run intent debug" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Intent trace unavailable");

    await user.click(screen.getByRole("button", { name: "Retry" }));
    const section = screen.getByRole("heading", { name: /Architectural intent debugger/ }).closest("section")!;
    expect(section).toHaveAttribute("aria-busy", "true");
    await act(async () => { resolveReq(unknownReport); });

    expect(await screen.findByText(/Unknown — citation missing \(never inferred from code\)/)).toBeVisible();
    expect(screen.getByText("DocumentedFact")).toBeVisible();
    expect(screen.getByText("MeasuredObservation")).toBeVisible();
    expect(screen.getByText("Hypothesis")).toBeVisible();
    expect(screen.getByText("offline_sync")).toBeVisible();
    expect(screen.getByText("export_batch")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Amend decision (Person-only)" }));
    expect(onAmend).toHaveBeenCalledWith("dec-007");
  });

  it("renders ComplexityReductionPanel with extracted helper counts, rejected shortcuts, Unknown unmeasured warning, and RealityCompareCard wiring", async () => {
    const user = userEvent.setup();
    const report: RealityComplexityReport = {
      runId: "real-1", baselineDecisionPoints: 24, recommendedCandidate: "c1", humanAdoptionRequired: true,
      summary: "Shared helper reduces decision points by 29% while preserving cancellation.",
      candidates: [
        { candidateId: "c1", label: "Shared helper", worktreeBranch: "reality/helper", totalDecisionPoints: 17, primaryDecisionPoints: 12, helperDecisionPoints: 5, maxNestingDepth: 2, nonBlankLines: 80, reductionPermille: 292, addedDependencies: [], checksPreserved: true, outcome: "recommended_for_human_adoption", rejectionReasons: [], rationale: "All checks preserved" },
        { candidateId: "c2", label: "Shortcut", worktreeBranch: "reality/shortcut", totalDecisionPoints: 11, primaryDecisionPoints: 11, helperDecisionPoints: 0, maxNestingDepth: 2, nonBlankLines: 40, reductionPermille: 542, addedDependencies: ["extra-pkg"], checksPreserved: false, outcome: "rejected", rejectionReasons: ["Cancellation dropped"], rationale: "Ignored AbortSignal" },
        { candidateId: "c3", label: "Unmeasured", worktreeBranch: "reality/unmeasured", totalDecisionPoints: 28, primaryDecisionPoints: 25, helperDecisionPoints: 3, maxNestingDepth: 3, nonBlankLines: 90, reductionPermille: -150, addedDependencies: [], checksPreserved: false, outcome: "uncertain_keep_baseline", rejectionReasons: [], rationale: "Coverage incomplete" },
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
    expect(screen.getByText(/Unknown — unmeasured evidence or checks incomplete/)).toBeVisible();
    expect(screen.getByText("Cancellation dropped")).toBeVisible();
    expect(screen.getByText("+1 (extra-pkg)")).toBeVisible();
    expect(screen.getByText("Human adoption required")).toBeVisible();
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

  it("renders TimeMachinePanel inside WorkspacesCard with separate Git replay vs Build/test verification, conflict hunk, and direct revert comparison", async () => {
    const user = userEvent.setup();
    const conflictResponse: TimeMachineReplayResponse = {
      status: "stoppedIncompatible", targetCommit: "a19f02d", sourceRepoUntouched: true,
      survivingCapabilities: ["Search index (c4019ab)", "Prefs save (d88a21e)"], survivingTreePaths: ["src/search.ts", "src/prefs.ts"],
      firstIncompatibleCommit: { commitId: "b7e310c", capabilityId: "Export cache", conflictingPaths: ["src/export/cache.ts"], missingSymbols: ["legacyCache"] },
      conflictFiles: ["src/export/cache.ts"],
      dependencyTrace: [{ fromCommit: "a19f02d", toCommit: "b7e310c", reason: "Export depends on removed cache", sharedPaths: ["src/export/cache.ts"], sharedSymbols: ["exportCsv"] }],
      directRevertComparison: { clean: false, conflictFiles: ["src/export/cache.ts"], preservedOverDirectRevert: ["Search index", "Prefs save"], lostCapabilities: ["Search index", "Prefs save"] },
    };
    vi.spyOn(client, "request").mockResolvedValue(conflictResponse);
    render(<WorkspacesCard state={{ projectId: "p1", workspaces: [], grants: [], takeovers: [] } satisfies CrewWorkspacesState} />);
    expect(screen.getByText("Disposable checkout · Source Git history untouched")).toBeVisible();
    await user.type(screen.getByLabelText("Target commit"), "a19f02d");
    await user.click(screen.getByRole("button", { name: "Run bounded replay" }));
    expect(await screen.findByText(/Halted at firstIncompatibleCommit/)).toBeVisible();
    expect(screen.getByText("Git replay: Conflict halted")).toBeVisible();
    expect(screen.getByText("Build/test verification: Not run (Conflict)")).toBeVisible();
    expect(screen.getAllByText("Build/test verification: Not run (Git replay only)")).toHaveLength(2);
    expect(screen.getByLabelText("Redacted conflict files")).toHaveTextContent("CONFLICT (read-only · secrets redacted): src/export/cache.ts");
    expect(screen.getByText(/Preserved over direct revert: Search index, Prefs save/)).toBeVisible();
    let rejectReplay!: (e: Error) => void;
    vi.spyOn(client, "request").mockImplementation(() => new Promise((_r, reject) => { rejectReplay = reject; }));
    render(<TimeMachinePanel projectId="p1" />);
    await user.type(screen.getAllByLabelText("Target commit")[1]!, "deadbeef");
    await user.click(screen.getAllByRole("button", { name: "Run bounded replay" })[1]!);
    await act(async () => { rejectReplay(new Error("Replay stopped — workspace cleaned")); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Replay stopped — workspace cleaned");
  });
});
