import { ActivityRecords } from "./ActivityRecords";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import {
  ContinuityCard,
  FeatureHealthCard,
  ProjectReturnBriefing,
  RealityCompareCard,
  ReturnBriefingCard,
  WorkspacesCard,
  clearProviderHold,
  crewNextGenApi,
  getBriefing,
  resumeCheckpoint,
  revokeRoleGrant,
  validatePathSegment,
} from "./index";

afterEach(() => {
  vi.restoreAllMocks();
});

const TS = "2026-12-14T06:00:00Z";

const sampleBriefing: CrewReturnBriefing = {
  projectId: "p1",
  verifiedOutcomes: [
    { id: "b1", source: "ledger", title: "invoice-export unit suite", summary: "48/48 passing", severity: "info", updatedAt: TS },
  ],
  unresolvedBlockers: [
    { id: "b2", source: "continuity", title: "Provider quota exhausted", summary: "Paused on feat/invoice-export (PauseForOwner)", severity: "warn", updatedAt: TS },
  ],
  decisionsNeedingAttention: [
    { id: "b3", source: "decisions", title: "Workspace theme rule v1", summary: "Challenged by offline restart replay", severity: "warn", updatedAt: TS },
  ],
  pausedCheckpoints: [
    { id: "b4", source: "continuity", title: "ckpt-4f91a2", summary: "Waiting for owner Resume or Abandon", severity: "warn", updatedAt: TS },
  ],
  discoveredRegressions: [
    { id: "b5", source: "maintenance", title: "Offline cold restart", summary: "Resets explicit theme choice at rev a64ec80c", severity: "error", updatedAt: TS },
  ],
  recommendedNextActions: ["Review checkpoint ckpt-4f91a2 before resuming."],
  routines: [
    {
      id: "rt-1", projectId: "p1", name: "Deploy staging preview", triggerKind: "ci_failure",
      actionKind: "prepare_linked_pr", requiresApproval: true, enabled: true, createdBy: "person", createdAt: TS, updatedAt: TS,
    },
  ],
  generatedAt: "2026-12-14T06:20:00Z",
};

const sampleContinuity: CrewContinuityState = {
  projectId: "p1",
  checkpoints: [
    {
      id: "ckpt-4f91a2", projectId: "p1", runId: "run-1", botId: "builder", objective: "Export invoices",
      completedSteps: ["unit tests"], changedFiles: ["src/export.ts"], assumptions: [], remainingTasks: ["open PR"],
      verifiedEvidence: ["48/48 tests"], replaySafety: "after_accept",
      interruptionReason: "Provider quota reached after pushing feat/invoice-export.",
      status: "paused_for_owner", createdAt: TS, updatedAt: TS,
    },
  ],
  activeHolds: [
    { id: "hold-1", projectId: "p1", provider: "anthropic", model: "claude-sonnet-4", reason: "quota_exhausted", heldUntil: "2026-12-14T07:00:00Z", createdAt: TS },
    { id: "hold-stale", projectId: "p1", provider: "openai", model: "gpt-5-codex", reason: "transient_outage", heldUntil: "2026-12-14T05:00:00Z", createdAt: TS, clearedAt: TS },
  ],
  policies: [
    {
      projectId: "p1", botId: "builder", mode: "strict",
      orderedTargets: [{ provider: "anthropic", model: "claude-sonnet-4" }, { provider: "openai", model: "gpt-5-codex" }],
      requireCapabilityParity: true, updatedBy: "person", updatedAt: TS,
    },
  ],
};

const sampleWorkspaces: CrewWorkspacesState = {
  projectId: "p1",
  workspaces: [
    { id: "ws-1", projectId: "p1", runId: "run-1", role: "frontend", worktreePath: "wt/invoice-export", memoryBudgetMb: 512, status: "active", createdAt: TS },
    { id: "ws-2", projectId: "p1", runId: "run-1", role: "delivery", browserProfileId: "staging-pr-412", memoryBudgetMb: 256, status: "paused_for_takeover", createdAt: TS },
  ],
  grants: [
    { id: "gr-1", projectId: "p1", role: "reviewer", appId: "wt/invoice-ro", scope: "read", expiresAt: "42m left", grantedBy: "person", createdAt: TS },
    { id: "gr-2", projectId: "p1", role: "frontend", appId: "wt/invoice-export", scope: "write", expiresAt: "18m left", grantedBy: "person", createdAt: TS },
    { id: "gr-3", projectId: "p1", role: "delivery", appId: "staging-pr-412", scope: "deploy_preview", expiresAt: "9m left", grantedBy: "person", createdAt: TS },
  ],
  takeovers: [
    { workspaceId: "ws-1", active: false, epoch: 7n, secretInDom: false },
    { workspaceId: "ws-2", active: true, epoch: 8n, viewerId: "owner-1", secretInDom: false },
  ],
};

const sampleRealityRun: CrewRealityRun = {
  id: "real-1",
  projectId: "p1",
  title: "Theme persistence strategy",
  requirement: "Preserve explicit user theme choices across offline cold restarts.",
  baseRevision: "a64ec80c",
  fixtureDigest: "sha256:9d4f2c1b",
  criteria: { requireOfflineCompatible: true, requireAccessibilityPassed: true, maxLatencyP95Ms: 50, maxMemoryPeakMb: 200 },
  timeBudgetSecs: 600,
  spendBudgetCents: 200,
  status: "inconclusive",
  tradeOffSummary: "Candidate A satisfies all 6 hard gates at +14 ms p95 latency and +36 MB memory; Candidate B failed the offline hard gate.",
  createdBy: "person",
  createdAt: TS,
  updatedAt: TS,
  candidates: [
    {
      id: "cand-a", runId: "real-1", projectId: "p1", label: "Candidate A · Override col", worktreeBranch: "reality/override-col",
      status: "passed", functionalPassed: true, existingTestsPassed: true, latencyP95Ms: 42, memoryPeakMb: 148,
      migrationCompatible: true, offlineCompatible: true, accessibilityPassed: true, securityPassed: true, metrics: {}, createdAt: TS, updatedAt: TS,
    },
    {
      id: "cand-b", runId: "real-1", projectId: "p1", label: "Candidate B · Source flag", worktreeBranch: "reality/source-flag",
      status: "failed", functionalPassed: true, existingTestsPassed: true, latencyP95Ms: 28, memoryPeakMb: 112,
      migrationCompatible: true, offlineCompatible: false, accessibilityPassed: true, securityPassed: true, metrics: {}, createdAt: TS, updatedAt: TS,
    },
  ],
};

const sampleMaintenance: CrewMaintenanceState = {
  projectId: "p1",
  features: [
    {
      id: "feat-1", projectId: "p1", featureKey: "theme-persistence", title: "Workspace theme persistence",
      healthState: "verified", boundDecisionIds: ["dec-1"], boundCheckIds: ["chk-1", "chk-2", "chk-3"],
      boundPaths: ["src/theme.ts"], boundDesignFrames: [], verifiedRevision: "d41f92b0", repairAttemptsForRev: 0, watcherEnabled: true, createdAt: TS, updatedAt: TS,
    },
    {
      id: "feat-2", projectId: "p1", featureKey: "offline-recovery", title: "Offline restart recovery",
      healthState: "at_risk", boundDecisionIds: ["dec-2"], boundCheckIds: ["chk-4"],
      boundPaths: ["src/offline.ts"], boundDesignFrames: [], repairAttemptsForRev: 0, watcherEnabled: true, createdAt: TS, updatedAt: TS,
    },
    {
      id: "feat-3", projectId: "p1", featureKey: "csv-export", title: "Invoice CSV date export",
      healthState: "invalidated", boundDecisionIds: ["dec-3"], boundCheckIds: ["chk-5", "chk-6"],
      boundPaths: ["export/csv.ts"], boundDesignFrames: [], repairAttemptsForRev: 1, watcherEnabled: false, createdAt: TS, updatedAt: TS,
    },
    {
      id: "feat-4", projectId: "p1", featureKey: "login-redirect", title: "Login redirect next param",
      healthState: "restored", boundDecisionIds: ["dec-4"], boundCheckIds: ["chk-7"],
      boundPaths: ["auth/redirect.ts"], boundDesignFrames: [], repairAttemptsForRev: 1, watcherEnabled: true, createdAt: TS, updatedAt: TS,
    },
  ],
};

describe("Pass 614 Next-Gen Crew cards", () => {
  it("renders ReturnBriefingCard with all 5 deterministic ledger buckets and approval pause", async () => {
    const user = userEvent.setup();
    const onApprove = vi.fn();
    const onStop = vi.fn();
    render(<ReturnBriefingCard briefing={sampleBriefing} onApproveRoutine={onApprove} onStopRoutine={onStop} />);

    expect(screen.getByText("Return Briefing")).toBeVisible();
    expect(screen.getByText("LLM-free · Ledger only")).toBeVisible();
    expect(screen.getByText("Ledger outcomes")).toBeVisible();
    expect(screen.getByText("Unresolved blockers")).toBeVisible();
    expect(screen.getByText("Challenged decisions")).toBeVisible();
    expect(screen.getByText("Paused checkpoints")).toBeVisible();
    expect(screen.getByText("Discovered regressions")).toBeVisible();
    expect(screen.getByText("Routine chain paused · Approval needed")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Approve next step" }));
    expect(onApprove).toHaveBeenCalledWith(sampleBriefing.routines[0]);
    await user.click(screen.getByRole("button", { name: "Stop routine" }));
    expect(onStop).toHaveBeenCalledWith(sampleBriefing.routines[0]);
  });

  it("renders ContinuityCard with Strict default, PauseForOwner Resume/Abandon, and Clear hold", async () => {
    const user = userEvent.setup();
    const onSelectMode = vi.fn();
    const onResume = vi.fn();
    const onAbandon = vi.fn();
    const onClearHold = vi.fn();

    render(
      <ContinuityCard
        state={sampleContinuity}
        onSelectMode={onSelectMode}
        onResumeCheckpoint={onResume}
        onAbandonCheckpoint={onAbandon}
        onClearHold={onClearHold}
      />,
    );

    expect(screen.getByText("Continuity paused · PauseForOwner")).toBeVisible();
    expect(screen.getByText("Persisted hold reset")).toBeVisible();
    expect(screen.getByText("After external action")).toBeVisible();

    const strictRadio = screen.getByRole("radio", { name: /Strict \(NoSilentModelSwap\)/ });
    const fallbackRadio = screen.getByRole("radio", { name: /Authorized fallback/ });
    expect(strictRadio).toBeChecked();
    expect(fallbackRadio).not.toBeChecked();

    await user.click(fallbackRadio);
    expect(onSelectMode).toHaveBeenCalledWith("authorized_fallback", sampleContinuity.policies[0], "builder");
    await user.click(screen.getByRole("button", { name: "Resume" }));
    expect(onResume).toHaveBeenCalledWith(sampleContinuity.checkpoints[0]);
    await user.click(screen.getByRole("button", { name: "Abandon" }));
    expect(onAbandon).toHaveBeenCalledWith(sampleContinuity.checkpoints[0]);
    await user.click(screen.getByRole("button", { name: "Clear hold" }));
    expect(onClearHold).toHaveBeenCalledWith(sampleContinuity.activeHolds[0]);

    await user.click(screen.getByRole("button", { name: "Inspect checkpoint" }));
    expect(screen.getByText("Completed steps")).toBeVisible();
    expect(screen.getByText("unit tests")).toBeVisible();
    expect(screen.getByText("src/export.ts")).toBeVisible();
    expect(screen.getByText("48/48 tests")).toBeVisible();
  });

  it("renders WorkspacesCard with expiring grants Revoke, Take/Release control, and SecretGuard active", async () => {
    const user = userEvent.setup();
    const onRevoke = vi.fn();
    const onTake = vi.fn();
    const onRelease = vi.fn();

    render(
      <WorkspacesCard
        state={sampleWorkspaces}
        onRevokeGrant={onRevoke}
        onTakeControl={onTake}
        onReleaseControl={onRelease}
      />,
    );

    expect(screen.getByText("Read")).toBeVisible();
    expect(screen.getByText("Write")).toBeVisible();
    expect(screen.getByText("Deploy preview")).toBeVisible();
    expect(screen.getByText("Browser control · Epoch 7")).toBeVisible();
    expect(screen.queryByText("SecretGuard active")).toBeNull();

    await user.click(screen.getAllByRole("button", { name: "Revoke" })[2]!);
    expect(onRevoke).toHaveBeenCalledWith(sampleWorkspaces.grants[2]);
    await user.click(screen.getAllByRole("button", { name: "Take control" })[0]!);
    expect(onTake).toHaveBeenCalledWith("ws-1");
    await user.click(screen.getAllByRole("button", { name: "Release control" })[1]!);
    expect(onRelease).toHaveBeenCalledWith("ws-2");
  });

  it("renders RealityCompareCard side-by-side with No winner / Inconclusive and zero AI-preference copy", async () => {
    const user = userEvent.setup();
    const onCancel = vi.fn();
    const { container } = render(<RealityCompareCard run={sampleRealityRun} onCancelRun={onCancel} />);

    expect(screen.getByText("No winner · Inconclusive")).toBeVisible();
    expect(screen.getByText("Base rev a64ec80c")).toBeVisible();
    expect(screen.getByText("Fixture sha256:9d4f2c1b")).toBeVisible();

    const table = screen.getByRole("table", { name: "Candidate comparison matrix" });
    expect(within(table).getByText("Pass · 6/6")).toBeVisible();
    expect(within(table).getByText("Fail · 5/6")).toBeVisible();
    expect(within(table).getByText("42 ms")).toBeVisible();
    expect(within(table).getByText("28 ms")).toBeVisible();
    expect(within(table).getByText("148 MB")).toBeVisible();
    expect(within(table).getByText("112 MB")).toBeVisible();
    expect(container.textContent).not.toMatch(/AI recommended|Best pick|Auto-selected winner|AI preference/i);

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalledWith(sampleRealityRun);
  });

  it("renders FeatureHealthCard with explicit text badges and reversible watcher pause preserving evidence", async () => {
    const user = userEvent.setup();
    const onToggleWatcher = vi.fn();
    const onProposeRepair = vi.fn();

    render(
      <FeatureHealthCard
        state={sampleMaintenance}
        onToggleWatcher={onToggleWatcher}
        onProposeRepair={onProposeRepair}
      />,
    );

    expect(screen.getByText("Verified")).toBeVisible();
    expect(screen.getByText("At risk")).toBeVisible();
    expect(screen.getByText("Invalidated")).toBeVisible();
    expect(screen.getByText("Restored")).toBeVisible();
    expect(screen.getByText("Watcher paused · Evidence preserved")).toBeVisible();

    await user.click(screen.getAllByRole("button", { name: "Propose bounded repair" })[0]!);
    expect(onProposeRepair).toHaveBeenCalledWith(sampleMaintenance.features[1]);
    await user.click(screen.getAllByRole("button", { name: "Pause watcher" })[0]!);
    expect(onToggleWatcher).toHaveBeenCalledWith(sampleMaintenance.features[0], false);
  });

  it("validates API path segments strictly and calls typed endpoints", async () => {
    for (const bad of ["", ".", "..", "a/b", "a\\b", "a..b", "foo%2fbar"]) {
      expect(() => validatePathSegment(bad)).toThrow("Invalid Crew Next-Gen path segment.");
      expect(() => getBriefing(bad)).toThrow("Invalid Crew Next-Gen path segment.");
      expect(() => resumeCheckpoint("p1", bad)).toThrow("Invalid Crew Next-Gen path segment.");
    }

    const spy = vi.spyOn(client, "request").mockResolvedValue({} as never);
    await clearProviderHold("proj-1", "hold-9");
    expect(spy).toHaveBeenCalledWith("DELETE", "/api/crew/projects/proj-1/continuity/holds/hold-9");

    await revokeRoleGrant("proj-1", "grant-4");
    expect(spy).toHaveBeenCalledWith("DELETE", "/api/crew/projects/proj-1/workspaces/grants/grant-4");

    const api = crewNextGenApi("proj-1");
    await api.setFeatureWatcher("feat-2", { enabled: false });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/maintenance/features/feat-2/watcher",
      { enabled: false },
    );
  });
});

it("reads only the requested Activity record and hides it after project change", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(client, "request").mockResolvedValue(sampleMaintenance);
  const view = render(<ActivityRecords key="p1" projectId="p1" />);
  expect(read).not.toHaveBeenCalled();
  await user.click(screen.getByText("Feature health"));
  expect(await screen.findByText("Workspace theme persistence")).toBeVisible();
  expect(read).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledWith("GET", "/api/crew/projects/p1/maintenance", undefined, expect.any(AbortSignal));
  view.rerender(<ActivityRecords key="p2" projectId="p2" />);
  expect(screen.queryByText("Workspace theme persistence")).toBeNull();
  expect(read).toHaveBeenCalledTimes(1);
});

it("wires Continuity fallback policy through ActivityRecords", async () => {
  const user = userEvent.setup();
  const request = vi.spyOn(client, "request").mockImplementation(async (method, path, body) => {
    if (method === "GET" && path === "/api/crew/projects/p1/continuity") return sampleContinuity;
    if (method === "GET" && path === "/api/crew/projects/p1/profile") {
      return {
        project_id: "p1",
        roster: [
          { id: "builder", enabled: true },
          { id: "reviewer", enabled: true },
        ],
      } as never;
    }
    if (method === "POST" && path === "/api/crew/projects/p1/continuity/policy") {
      return { ...sampleContinuity.policies[0], ...(body as object) };
    }
    throw new Error(`unexpected ${method} ${path}`);
  });
  render(<ActivityRecords projectId="p1" />);
  await user.click(screen.getByText("Continuity"));
  await screen.findByText("Continuity paused · PauseForOwner");
  expect(screen.getByRole("combobox", { name: "Policy bot" })).toHaveValue("builder");
  expect(screen.getByText("Per-bot policy · builder")).toBeVisible();
  await user.selectOptions(screen.getByRole("combobox", { name: "Policy bot" }), "reviewer");
  expect(screen.getByRole("radio", { name: /Authorized fallback/ })).toBeDisabled();
  expect(screen.getByText(/Ordered target selection is not designed yet/)).toBeVisible();
  await user.selectOptions(screen.getByRole("combobox", { name: "Policy bot" }), "builder");
  await user.click(screen.getByRole("radio", { name: /Authorized fallback/ }));
  await waitFor(() => expect(request).toHaveBeenCalledWith(
    "POST",
    "/api/crew/projects/p1/continuity/policy",
    {
      botId: "builder",
      mode: "authorized_fallback",
      orderedTargets: sampleContinuity.policies[0]!.orderedTargets,
      requireCapabilityParity: true,
    },
  ));
});

it("loads the briefing only on expansion and drops it on collapse", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(client, "request").mockResolvedValue(sampleBriefing);
  render(<ProjectReturnBriefing projectId="p1" />);
  expect(read).not.toHaveBeenCalled();
  const summary = screen.getByText("While you were away");
  await user.click(summary);
  expect(await screen.findByRole("region", { name: "Return Briefing" })).toBeVisible();
  expect(read).toHaveBeenCalledExactlyOnceWith("GET", "/api/crew/projects/p1/briefing", undefined, expect.any(AbortSignal));
  await user.click(summary);
  await waitFor(() => expect(screen.queryByText("Return Briefing")).toBeNull());
});
