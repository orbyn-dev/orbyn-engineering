import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import type { AutonomousMaintenanceJob } from "../../../../generated/AutonomousMaintenanceJob";
import type { AutonomousMaintenancePolicy } from "../../../../generated/AutonomousMaintenancePolicy";
import type { CrewMaintenanceState } from "../../../../generated/CrewMaintenanceState";
import type { CrewReturnBriefing } from "../../../../generated/CrewReturnBriefing";
import type { FutureStateRehearsalResponse } from "../../../../generated/FutureStateRehearsalResponse";
import type { ImmunityProjectView } from "../../../../generated/ImmunityProjectView";
import { ActivityRecords, RecordDestination } from "../ActivityRecords";
import { FeatureHealthCard } from "../FeatureHealthCard";
import { ReturnBriefingCard } from "../ReturnBriefingCard";
import {
  AutonomousMaintenancePanel,
  BugImmunityPanel,
  FutureStateRehearsalPanel,
} from "../futures";

afterEach(() => { vi.restoreAllMocks(); });

const TS = "2026-12-29T10:00:00Z";
const samplePolicy: AutonomousMaintenancePolicy = {
  projectId: "p1", mode: "autonomous", enabledWorkflows: ["counterexamples", "bug_immunity"],
  allowedPaths: ["src/**", "crates/**"], allowedTools: ["cargo_test", "vitest"], allowedRoles: ["builder", "reviewer"],
  approvedRunnerDigest: "sha256:9f4c2b18", maxConcurrency: 2, timeBudgetSecs: 1800, costBudgetCents: 800,
  quietHoursStart: 22, quietHoursEnd: 7, paused: false, revoked: false, policyVersion: "v2", updatedAt: TS,
};
const sampleJobs: AutonomousMaintenanceJob[] = [
  { jobKey: "job-1", projectId: "p1", workflow: "counterexamples", sourceRevision: "a41c9e2", triggerOrigin: "regression", status: "completed", provisionalOnly: false, hadExternalSideEffect: false, receiptConfirmed: true, spentTimeSecs: 45, spentCostCents: 142, summary: "fix(reviews): ignore stale reply", createdAt: TS, updatedAt: TS },
  { jobKey: "job-2", projectId: "p1", workflow: "bug_immunity", sourceRevision: "a41c9e2", triggerOrigin: "restart", featureKey: "ce-auth-race", parentJobKey: "ce-auth-race", status: "paused_uncertain_effect", provisionalOnly: true, hadExternalSideEffect: true, receiptConfirmed: false, spentTimeSecs: 10, spentCostCents: 20, summary: "Interrupted during commit", createdAt: TS, updatedAt: TS },
  { jobKey: "job-3", projectId: "p1", workflow: "intent_debugger", sourceRevision: "a41c9e2", triggerOrigin: "conflict", featureKey: "intent-cache", status: "escalated", provisionalOnly: false, hadExternalSideEffect: false, receiptConfirmed: true, spentTimeSecs: 12, spentCostCents: 15, summary: "Rule dec-019 conflicts", escalationReason: "ConflictingRequirements on dec-019", createdAt: TS, updatedAt: TS },
];

const sampleImmunity: ImmunityProjectView = {
  enabled: true,
  rules: [
    {
      id: "rule-prop", projectId: "p1", title: "imm-stale-owner-reply", sourceComponent: "reviews", sourceRevision: "e421c7a",
      pattern: "ownershipHandoff", state: "proposed", digest: "sha256:88d1",
      effectiveness: { truePositives: 2, falsePositives: 0, controlsPassed: 2, controlsFailed: 0, falsePositiveRatePermille: 0, needsReview: false, recommendRetire: false },
      createdAt: TS, updatedAt: TS,
    },
    {
      id: "rule-act", projectId: "p1", title: "imm-selection-identity", sourceComponent: "inbox", sourceRevision: "a41c9e2",
      pattern: "ownershipHandoff", state: "active", digest: "sha256:4b12",
      effectiveness: { truePositives: 3, falsePositives: 0, controlsPassed: 3, controlsFailed: 0, falsePositiveRatePermille: 0, needsReview: false, recommendRetire: false },
      createdAt: TS, updatedAt: TS,
    },
    {
      id: "rule-rej", projectId: "p1", title: "imm-eager-reset", sourceComponent: "profile", sourceRevision: "90b4e12",
      pattern: "ownershipHandoff", state: "rejected", digest: "sha256:31aa",
      effectiveness: { truePositives: 0, falsePositives: 1, controlsPassed: 0, controlsFailed: 1, falsePositiveRatePermille: 1000, needsReview: true, recommendRetire: true },
      createdAt: TS, updatedAt: TS,
    },
  ],
  runs: [
    {
      runId: "run-1", ruleId: "rule-prop", ruleDigest: "sha256:88d1", sourceRevision: "e421c7a", componentId: "billing",
      provisional: true, attackReproducedTwice: true,
      minimizedSteps: [
        { kind: "startWork", op: "fetchReview(#41)", owner: "initial", holdMs: 10 },
        { kind: "transferOwnership", op: "select(#42)", owner: "current", holdMs: 15 },
        { kind: "probe", op: "ignoreLateReply", owner: "current", holdMs: 5 },
      ],
      positiveControlPassed: true, negativeControlPassed: true, falsePositives: 0, cancelled: false,
      verdict: "fixVerifiedWithControls",
      effectiveness: { truePositives: 2, falsePositives: 0, controlsPassed: 2, controlsFailed: 0, falsePositiveRatePermille: 0, needsReview: false, recommendRetire: false },
      evaluatedAt: TS,
    },
  ],
};

describe("Engineering Futures UI — Maintenance, Immunity, and Future State Rehearsal", () => {
  it("supports keyboard radiogroup, save/pause/revoke, PausedUncertainEffect, escalations, and error edit preservation", async () => {
    const user = userEvent.setup();
    let failNextSave = true;
    const req = vi.spyOn(client, "request").mockImplementation(async (method, path, body) => {
      if (method === "PUT" && path === "/api/crew/projects/p1/maintenance/policy") {
        if (failNextSave) { failNextSave = false; throw new Error("Missing verified runner"); }
        return { ...samplePolicy, ...(body as object) };
      }
      if (method === "POST" && path === "/api/crew/projects/p1/maintenance/pause") return { ...samplePolicy, paused: (body as { paused: boolean }).paused };
      if (method === "POST" && path === "/api/crew/projects/p1/maintenance/revoke") return { ...samplePolicy, mode: "off", revoked: true, paused: true };
      throw new Error(`unexpected ${method} ${path}`);
    });

    render(<AutonomousMaintenancePanel projectId="p1" initialPolicy={samplePolicy} initialJobs={sampleJobs} />);
    expect(screen.getByText(/Paused — prior effect uncertain after restart/)).toBeVisible();
    expect(screen.getByText("PausedUncertainEffect")).toBeVisible();
    expect(screen.getByText(/Needs You · intent-cache/)).toBeVisible();
    const continuousRadio = screen.getByRole("radio", { name: /Continuous/ });
    screen.getByRole("radio", { name: /Autonomous/ }).focus();
    await user.keyboard("{ArrowRight}");
    expect(continuousRadio).toHaveAttribute("aria-checked", "true");
    const costInput = screen.getByLabelText("Cost cap (cents)");
    await user.clear(costInput);
    await user.type(costInput, "1000");
    await user.clear(screen.getByLabelText("Continuous interval (s)"));
    await user.type(screen.getByLabelText("Continuous interval (s)"), "900");
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    const contDialog = screen.getByRole("alertdialog", { name: "Confirm continuous autonomous maintenance" });
    expect(contDialog).not.toHaveAttribute("aria-modal");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm continuous mode" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Missing verified runner");
    expect(costInput).toHaveValue(1000);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Saved policy (continuous).")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Pause maintenance" }));
    await waitFor(() => expect(req).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/maintenance/pause", { paused: true }));
    await user.click(screen.getByRole("button", { name: "Pause & Revoke" }));
    await user.click(within(screen.getByRole("alertdialog", { name: "Confirm revoke autonomous maintenance" })).getByRole("button", { name: "Confirm revoke" }));
    await waitFor(() => expect(req).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/maintenance/revoke"));
    expect(await screen.findByText("Maintenance revoked. Active workers may take time to stop.")).toBeVisible();
  });

  it("targets one uncertain receipt, including on retry, and refreshes after resolution", async () => {
    const user = userEvent.setup();
    const refresh = vi.fn();
    const req = vi.spyOn(client, "request")
      .mockRejectedValueOnce(new Error("Receipt unavailable"))
      .mockResolvedValueOnce(samplePolicy)
      .mockResolvedValueOnce({ ...samplePolicy, revoked: true });
    const job = sampleJobs[1]!;
    const jobs = [job, { ...job, jobKey: "job-4" }, { ...job, jobKey: "discarded", status: "cancelled" as const }];
    render(<AutonomousMaintenancePanel projectId="p1" initialPolicy={samplePolicy} initialJobs={jobs} onPolicyUpdated={refresh} />);
    const confirm = () => screen.getAllByRole("button", { name: "Confirm effect & resume" });
    expect(confirm()).toHaveLength(2);
    await user.click(confirm()[0]!);
    expect(await screen.findByRole("alert")).toHaveTextContent("Receipt unavailable");
    expect(refresh).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(req).toHaveBeenNthCalledWith(2, "POST", "/api/crew/projects/p1/maintenance/pause", { paused: false, jobKey: "job-2" });
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(confirm()).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Discard & revoke" }));
    expect(req).toHaveBeenCalledTimes(2);
    const discardDialog = screen.getByRole("alertdialog", { name: "Confirm revoke autonomous maintenance" });
    expect(discardDialog).toHaveTextContent(/job-4/);
    expect(discardDialog).toHaveTextContent(/queued, deferred, and active/i);
    await user.click(within(discardDialog).getByRole("button", { name: "Confirm revoke" }));
    expect(req).toHaveBeenLastCalledWith("POST", "/api/crew/projects/p1/maintenance/revoke", { jobKey: "job-4" });
    expect(refresh).toHaveBeenCalledTimes(2);
    expect(screen.queryByText("PausedUncertainEffect")).toBeNull();
  });

  it("requires project-wide confirmation before discarding an uncertain job, manages focus, and keeps cancel state-accurate", async () => {
    const user = userEvent.setup();
    const req = vi.spyOn(client, "request").mockResolvedValue({ ...samplePolicy, revoked: true });
    const job = sampleJobs[1]!;
    const jobs = [job, { ...job, jobKey: "job-4" }];
    const { rerender } = render(<AutonomousMaintenancePanel projectId="p1" initialPolicy={samplePolicy} initialJobs={jobs} />);
    const discardButtons = screen.getAllByRole("button", { name: "Discard & revoke" });
    await user.click(discardButtons[0]!);
    expect(req).not.toHaveBeenCalled();
    const jobDialog = screen.getByRole("alertdialog", { name: "Confirm revoke autonomous maintenance" });
    expect(jobDialog).toHaveTextContent(/project p1/i);
    expect(jobDialog).toHaveTextContent(/queued, deferred, and active/i);
    const cancelBtn = within(jobDialog).getByRole("button", { name: "Cancel" });
    expect(cancelBtn).toHaveFocus();
    expect(within(jobDialog).queryByRole("button", { name: "Keep paused" })).toBeNull();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(discardButtons[0]).toHaveFocus();
    await user.click(discardButtons[0]!);
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Cancel" }));
    expect(discardButtons[0]).toHaveFocus();
    expect(req).not.toHaveBeenCalled();
    expect(screen.getAllByRole("button", { name: "Confirm effect & resume" })).toHaveLength(2);
    await user.click(screen.getAllByRole("button", { name: "Discard & revoke" })[1]!);
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm revoke" }));
    expect(req).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/maintenance/revoke", { jobKey: "job-4" });

    rerender(<AutonomousMaintenancePanel projectId="p1" initialPolicy={{ ...samplePolicy, paused: true }} initialJobs={sampleJobs} />);
    await user.click(screen.getByRole("button", { name: "Pause & Revoke" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Keep paused" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();

    rerender(<AutonomousMaintenancePanel projectId="p1" initialPolicy={{ ...samplePolicy, paused: true, revoked: true }} initialJobs={sampleJobs} />);
    await user.click(screen.getByRole("button", { name: "Pause & Revoke" }));
    const revokedDialog = screen.getByRole("alertdialog");
    expect(within(revokedDialog).queryByRole("button", { name: "Keep paused" })).toBeNull();
    await user.click(within(revokedDialog).getByRole("button", { name: "Cancel" }));
    expect(req).toHaveBeenCalledTimes(1);
  });

  it("enforces continuous charges warning on Retry/intervening actions and validates budgets and intervals", async () => {
    const user = userEvent.setup();
    let failMode: "none" | "always" = "always";
    const req = vi.spyOn(client, "request").mockImplementation(async (_m, _p, body) => {
      if (failMode === "always") throw new Error("Save refused");
      return { ...samplePolicy, ...(body as object) };
    });
    render(<AutonomousMaintenancePanel projectId="p1" initialPolicy={samplePolicy} initialJobs={sampleJobs} />);
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Save refused");
    await user.click(screen.getByRole("radio", { name: /Continuous/ }));
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(req).toHaveBeenCalledTimes(1);
    const contDialog = screen.getByRole("alertdialog", { name: "Confirm continuous autonomous maintenance" });
    expect(contDialog).toHaveTextContent(/charges apply/i);
    await user.click(within(contDialog).getByRole("button", { name: "Cancel" }));
    expect(req).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm continuous mode" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Save refused");
    expect(req).toHaveBeenCalledTimes(2);

    const costInput = screen.getByLabelText("Cost cap (cents)");
    await user.clear(costInput);
    await user.type(costInput, "2000");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(req).toHaveBeenCalledTimes(2);
    const changedDialog = screen.getByRole("alertdialog", { name: "Confirm continuous autonomous maintenance" });
    await user.click(within(changedDialog).getByRole("button", { name: "Cancel" }));

    // Intervening failed non-continuous save clears continuous confirmation on Retry.
    await user.click(screen.getByRole("radio", { name: /Autonomous/ }));
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    expect(req).toHaveBeenCalledTimes(3);
    await user.click(screen.getByRole("radio", { name: /Continuous/ }));
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(req).toHaveBeenCalledTimes(3);
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm continuous mode" }));
    expect(req).toHaveBeenCalledTimes(4);

    // Intervening failed Pause & Revoke clears continuous confirmation on subsequent Save.
    await user.click(screen.getByRole("button", { name: "Pause & Revoke" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm revoke" }));
    expect(req).toHaveBeenCalledTimes(5);
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    expect(req).toHaveBeenCalledTimes(5);
    failMode = "none";
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm continuous mode" }));
    await waitFor(() => expect(req).toHaveBeenCalledTimes(6));
    expect(await screen.findByText("Saved policy (continuous).")).toBeVisible();

    // Validation errors clear stale statusMsg and block submit for time budget and continuous interval.
    const timeInput = screen.getByLabelText("Time budget (s)");
    await user.clear(timeInput);
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Time budget \(s\) must be at least 1 second/);
    expect(screen.queryByText("Saved policy (continuous).")).toBeNull();
    expect(req).toHaveBeenCalledTimes(6);
    await user.type(timeInput, "0");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Time budget \(s\) must be at least 1 second/);
    expect(req).toHaveBeenCalledTimes(6);
    await user.clear(timeInput);
    await user.type(timeInput, "1200");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Saved policy (continuous).")).toBeVisible();
    expect(req).toHaveBeenCalledTimes(7);

    const intervalInput = screen.getByLabelText("Continuous interval (s)");
    await user.clear(intervalInput);
    await user.click(screen.getByRole("button", { name: "Save policy" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Continuous interval \(s\) must be at least 1 second/);
    expect(screen.queryByText("Saved policy (continuous).")).toBeNull();
    expect(req).toHaveBeenCalledTimes(7);
    await user.type(intervalInput, "0");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Continuous interval \(s\) must be at least 1 second/);
    expect(req).toHaveBeenCalledTimes(7);
  });

  it("retries failed Revoke without falling back to Save and loads maintenance in while-away ReturnBriefing", async () => {
    const user = userEvent.setup();
    let failRevoke = true;
    const req = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      if (method === "POST" && path === "/api/crew/projects/p1/maintenance/revoke") {
        if (failRevoke) { failRevoke = false; throw new Error("Revoke failed"); }
        return { ...samplePolicy, mode: "off", revoked: true, paused: true };
      }
      if (method === "GET" && path === "/api/crew/projects/p1/briefing") return { projectId: "p1", verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], discoveredRegressions: [], pausedCheckpoints: [], recommendedNextActions: [], routines: [], generatedAt: TS };
      if (method === "GET" && path === "/api/crew/projects/p1/maintenance") return { projectId: "p1", features: [], policy: samplePolicy, jobs: sampleJobs };
      throw new Error(`unexpected ${method} ${path}`);
    });
    const { unmount } = render(<AutonomousMaintenancePanel projectId="p1" initialPolicy={samplePolicy} initialJobs={sampleJobs} />);
    await user.click(screen.getByRole("button", { name: "Pause & Revoke" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Confirm revoke" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Revoke failed");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(req).toHaveBeenCalledTimes(2));
    expect(req).not.toHaveBeenCalledWith("PUT", expect.anything(), expect.anything());
    unmount();
    render(<RecordDestination projectId="p1" destination="while-away" onBack={vi.fn()} />);
    expect(await screen.findByRole("region", { name: "Autonomous outcomes summary" })).toBeVisible();
  });

  it("wires AutonomousMaintenancePanel toggle in FeatureHealthCard and maintenance in ReturnBriefingCard", async () => {
    const user = userEvent.setup();
    const provJob: AutonomousMaintenanceJob = { ...sampleJobs[0]!, jobKey: "prov-exec:1", provisionalOnly: true };
    const maintState: CrewMaintenanceState = { projectId: "p1", features: [], policy: samplePolicy, jobs: [sampleJobs[0]!, provJob] };
    const briefing: CrewReturnBriefing = { projectId: "p1", verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], discoveredRegressions: [], pausedCheckpoints: [], recommendedNextActions: [], routines: [], generatedAt: TS };
    const { rerender } = render(<FeatureHealthCard state={{ projectId: "p1", features: [] }} />);
    expect(screen.queryByRole("heading", { name: "Autonomous maintenance policy" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Autonomous maintenance" }));
    expect(screen.getByRole("heading", { name: "Autonomous maintenance policy" })).toBeVisible();
    rerender(<FeatureHealthCard state={maintState} />);
    await user.click(screen.getByRole("button", { name: "Autonomous maintenance" }));
    expect(screen.queryByRole("heading", { name: "Autonomous maintenance policy" })).toBeNull();
    rerender(<ReturnBriefingCard briefing={briefing} maintenance={maintState} />);
    const summary = screen.getByRole("region", { name: "Autonomous outcomes summary" });
    expect(summary).toBeVisible();
    expect(within(summary).getByText("1")).toBeVisible();
    expect(screen.getByText("SQLite aggregate · 0 LLM calls")).toBeVisible();
  });

  it("supports BugImmunityPanel tablist keyboard nav, provisional vs accepted separation, Person-only decide, evaluate, and error/empty/cancel", async () => {
    const user = userEvent.setup();
    let attempts = 0;
    const req = vi.spyOn(client, "request").mockImplementation(async (method, path, body) => {
      if (method === "GET" && path === "/api/crew/projects/p1/counterexamples/immunity") {
        attempts += 1;
        if (attempts === 1) throw new Error("Runner offline");
        return sampleImmunity;
      }
      if (method === "POST" && path === "/api/crew/projects/p1/counterexamples/immunity/rules/rule-prop/decide") {
        return { ...sampleImmunity.rules[0], state: (body as { action: string }).action === "accept" ? "active" : "rejected" };
      }
      if (method === "POST" && path === "/api/crew/projects/p1/counterexamples/immunity/evaluate") {
        return { ...sampleImmunity.runs[0], runId: "run-new", cancelled: true, verdict: "cancelled" };
      }
      throw new Error(`unexpected ${method} ${path}`);
    });

    const { rerender } = render(<BugImmunityPanel projectId="p1" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Runner offline");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Provisional executions (automatic · non-binding)")).toBeVisible();
    expect(screen.getByText("Accepted & historical immunity rules")).toBeVisible();

    const allTab = screen.getByRole("tab", { name: /All \(3\)/ });
    allTab.focus();
    await user.keyboard("{ArrowRight}");
    const proposedTab = screen.getByRole("tab", { name: /Proposed \(1\)/ });
    expect(proposedTab).toHaveAttribute("aria-selected", "true");
    expect(proposedTab).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Accept rule" }));
    await waitFor(() => expect(req).toHaveBeenCalledWith(
      "POST", "/api/crew/projects/p1/counterexamples/immunity/rules/rule-prop/decide",
      { action: "accept", digest: "sha256:88d1" },
    ));

    await user.click(screen.getByRole("tab", { name: /Active \(2\)/ }));
    const acceptedItem = within(screen.getByRole("list", { name: "Decided immunity rules" }))
      .getByText(/imm-stale-owner-reply/)
      .closest("li")!;
    await user.click(within(acceptedItem).getByRole("button", { name: "Inspect diff" }));
    await user.click(screen.getByRole("button", { name: "Evaluate target" }));
    expect(await screen.findByText(/Evaluation cancelled — incomplete run is not a pass/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Accept rule" })).toBeDisabled();

    rerender(<BugImmunityPanel projectId="p1" initialView={{ enabled: true, rules: [], runs: [] }} staleEvidence pausedUncertainEffect />);
    expect(screen.getByText("No immunity rules proposed yet.")).toBeVisible();
    expect(screen.getByText("PausedUncertainEffect")).toBeVisible();
    expect(screen.getByText("Stale evidence")).toBeVisible();
  });

  it("renders FutureStateRehearsalPanel 5-step timeline, downgrade refusal, stale revision, loading aria-busy, and cancel", async () => {
    const user = userEvent.setup();
    let resolveRun!: (v: FutureStateRehearsalResponse) => void;
    const rehearsalResult: FutureStateRehearsalResponse = {
      revision: "a41c9e2", validForRevision: false, downgradeRefusedBeforeWrite: true, cleanControlPassed: true, cancelled: false,
      schemaFromVersion: 1, schemaToVersion: 2, binaryCompatibilityStatus: "storeFixturesOnlyUnverified",
      crashRecoveryVerified: true, agedRecordCount: 250, offlineDivergenceDetected: true,
      firstDivergentWrite: { stepIndex: 3, operation: { op: "reopen", asVersion: { version: 1, minCompatibleVersion: 1 } }, class: "lostUpdate", expectedDurable: "off", actualDurable: "team_default" },
      minimizedSteps: [
        { op: "seedProfile", version: { version: 1, minCompatibleVersion: 1 }, choice: "off" },
        { op: "upgrade", toVersion: { version: 2, minCompatibleVersion: 2 } },
        { op: "interruptWrite", pendingChoice: "team_default" },
        { op: "reopen", asVersion: { version: 1, minCompatibleVersion: 1 } },
        { op: "reconnect" },
      ],
    };
    const req = vi.spyOn(client, "request").mockImplementation(() => new Promise((resolve) => { resolveRun = resolve; }));

    render(<FutureStateRehearsalPanel projectId="p1" currentHeadRevision="f92b014" />);
    expect(screen.getByText("Disposable SQLite store · Live profile untouched")).toBeVisible();
    await user.selectOptions(screen.getByLabelText("Scenario"), "longLivedAgedState");
    await user.selectOptions(screen.getByLabelText("Scenario"), "offlineReconnect");
    await user.selectOptions(screen.getByLabelText("Scenario"), "realSchemaUpgradeCrash");
    await user.click(screen.getByRole("button", { name: "Run rehearsal" }));
    const section = screen.getByRole("heading", { name: "Future state upgrade rehearsal" }).closest("section")!;
    expect(section).toHaveAttribute("aria-busy", "true");
    await user.click(screen.getByRole("button", { name: "Stop waiting" }));
    expect(req.mock.calls.at(-1)?.[3]?.aborted).toBe(true);
    expect(screen.getByText(/The rehearsal may still be running/)).toBeVisible();
    await act(async () => { resolveRun(rehearsalResult); });
    expect(screen.queryByText(/Fail-closed downgrade verified/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Run rehearsal" }));
    expect(req).toHaveBeenLastCalledWith("POST", "/api/crew/projects/p1/futures/rehearsal", expect.objectContaining({ scenarioKind: "realSchemaUpgradeCrash", targetRevision: "f92b014" }), expect.any(AbortSignal));
    await act(async () => { resolveRun(rehearsalResult); });
    expect(await screen.findByText(/Stale revision/)).toBeVisible();
    expect(screen.getByText(/Store fixtures only — desktop binaries unverified/)).toBeVisible();
    expect(screen.getByText("Crash recovery: Verified")).toBeVisible();
    expect(screen.getByText("Aged records: 250")).toBeVisible();
    expect(screen.getByText("Offline divergence detected")).toBeVisible();
    expect(screen.getByText(/Fail-closed downgrade verified/)).toBeVisible();
    expect(screen.getByText(/firstDivergentWrite at step 4/)).toBeVisible();

    const step1 = screen.getByRole("button", { name: /1\. Seed v1/ });
    await user.click(step1);
    expect(step1).toHaveAttribute("aria-current", "step");
    render(<FutureStateRehearsalPanel projectId="p2" initialResult={{ ...rehearsalResult, cleanControlPassed: false, firstDivergentWrite: { ...rehearsalResult.firstDivergentWrite!, stepIndex: 5 } }} />);
    expect(screen.getAllByText("Clean control: Failed").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText(/firstDivergentWrite at step 6/)).toBeVisible();
  });

  it("reaches BugImmunityPanel, FutureStateRehearsalPanel, and IntentDebuggerPanel from ActivityRecords launcher", async () => {
    const user = userEvent.setup();
    vi.spyOn(client, "request").mockImplementation(async (_m, path) => {
      if (path.endsWith("/counterexamples/immunity")) return sampleImmunity;
      if (path.endsWith("/profile")) return { project_id: "p1", roster: [] };
      if (path.endsWith("/briefing")) return { projectId: "p1", verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], discoveredRegressions: [], pausedCheckpoints: [], recommendedNextActions: [], routines: [], generatedAt: TS };
      if (path.endsWith("/continuity")) return { projectId: "p1", checkpoints: [], activeHolds: [], policies: [] };
      if (path.endsWith("/workspaces")) return { projectId: "p1", workspaces: [], grants: [], takeovers: [] };
      if (path.endsWith("/always-on")) return { projectId: "p1", observations: [], runnerLeases: [] };
      if (path.endsWith("/reality")) return { projectId: "p1", runs: [] };
      if (path.endsWith("/maintenance")) return { projectId: "p1", features: [] };
      return {};
    });

    render(<ActivityRecords projectId="p1" />);
    await screen.findByText(/No updates yet\./);
    await user.click(screen.getByRole("button", { name: "Bug immunity" }));
    expect(await screen.findByRole("heading", { name: "Bug immunity rules" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Upgrade rehearsal" }));
    expect(screen.getByRole("heading", { name: "Future state upgrade rehearsal" })).toBeVisible();
    // With no expected revision, core resolves the current Git HEAD at run time.
    vi.mocked(client.request).mockImplementationOnce(() => new Promise(() => {}));
    await user.click(screen.getByRole("button", { name: "Run rehearsal" }));
    const call = vi.mocked(client.request).mock.calls.find(([, path]) => path.endsWith("/futures/rehearsal"));
    expect(call?.[2]).toEqual({ seed: 6030, scenarioKind: "realSchemaUpgradeCrash", faultMode: "clean" });
    await user.click(screen.getByRole("button", { name: "Intent debugger" }));
    expect(call?.[3]?.aborted).toBe(true);
    expect(screen.getByRole("heading", { name: /Architectural intent debugger/ })).toBeVisible();
  });
});
