import { ActivityRecords, RecordDestination } from "./ActivityRecords";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { AlwaysOnState } from "../../../generated/AlwaysOnState";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import {
  AlwaysOnCard,
  ContinuityCard,
  FeatureHealthCard,
  ProjectReturnBriefing,
  RealityCompareCard,
  ReturnBriefingCard,
  WorkspacesCard,
} from "./index";
import { WorkspacesRecord } from "./WorkspacesRecord";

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
  pausedRoutineReceipts: [{ routineId: "rt-1", projectId: "p1", sourceRevision: "rev-1", hopCount: 0, status: "paused_for_approval", recordedAt: TS }],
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
    { id: "ws-1", projectId: "p1", runId: "run-1", role: "frontend", worktreePath: "wt/invoice-export", status: "active", createdAt: TS },
    { id: "ws-2", projectId: "p1", runId: "run-1", role: "delivery", browserProfileId: "staging-pr-412", status: "paused_for_takeover", createdAt: TS },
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
  tradeOffSummary: "Candidate A satisfies all 8 hard gates at +14 ms p95 latency and +36 MB memory; Candidate B failed the offline hard gate.",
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

const sampleAlwaysOn: AlwaysOnState = {
  projectId: "p1",
  observations: [
    {
      id: "obs-1", projectId: "p1", kind: "ci_failure", sourceKey: "github:ci",
      revision: "abc1234", dedupKey: "ci:main", summary: "Unit test failed",
      affectedDecisionIds: ["dec-1"], status: "open", firstSeenAt: TS, lastSeenAt: TS,
    },
  ],
  runnerLeases: [
    {
      projectId: "p1", jobKey: "step-watch", ownerHost: "laptop-mac",
      acquiredAt: TS, expiresAt: "2026-12-14T07:00:00Z", stuckDeadlineAt: "2026-12-14T07:30:00Z",
    },
  ],
};

describe("Pass 614 Next-Gen Crew cards", () => {
  it("renders ReturnBriefingCard with all 5 deterministic ledger buckets and approval pause", async () => {
    const user = userEvent.setup();
    const onApprove = vi.fn();
    const onStop = vi.fn();
    const { container } = render(<ReturnBriefingCard briefing={sampleBriefing} onApproveRoutine={onApprove} onStopRoutine={onStop} />);

    expect(screen.queryByRole("heading", { name: "Return Briefing" })).toBeNull();
    expect(screen.getByText("Verified record")).toBeVisible();
    expect(screen.queryByText("LLM-free · Ledger only")).toBeNull();
    expect(screen.queryByText(/Deterministic summary compiled/)).toBeNull();
    expect(container.textContent).not.toMatch(/2026-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z/);
    expect(container.textContent).not.toMatch(/compare_design_drift|hop 0/);
    expect(screen.getByText("Ledger outcomes")).toBeVisible();
    expect(screen.getByText("Unresolved blockers")).toBeVisible();
    expect(screen.getByText("Challenged decisions")).toBeVisible();
    expect(screen.getByText("Paused checkpoints")).toBeVisible();
    expect(screen.getByText("Discovered regressions")).toBeVisible();
    expect(screen.getByText("Routine chain paused · Approval needed")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Approve next step for Deploy staging preview" }));
    expect(onApprove).toHaveBeenCalledWith(sampleBriefing.routines[0], sampleBriefing.pausedRoutineReceipts?.[0]);
    await user.click(screen.getByRole("button", { name: "Delete routine Deploy staging preview" }));
    expect(onStop).not.toHaveBeenCalled();
    const confirmDialog = await screen.findByRole("dialog", { name: /Delete routine “Deploy staging preview”\?/ });
    await user.click(within(confirmDialog).getByRole("button", { name: "Delete routine" }));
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

    expect(screen.getByText("Continuity paused · Pause for owner")).toBeVisible();
    expect(screen.getByText("Persisted hold reset")).toBeVisible();
    expect(screen.getByText("After external action")).toBeVisible();
    expect(document.body.textContent).not.toContain("NoSilentModelSwap");
    expect(document.body.textContent).not.toContain("PauseForOwner");

    const strictRadio = screen.getByRole("radio", { name: /Strict — keeps selected model/ });
    const fallbackRadio = screen.getByRole("radio", { name: /Authorized fallback/ });
    expect(strictRadio).toBeChecked();
    expect(fallbackRadio).not.toBeChecked();

    await user.click(fallbackRadio);
    expect(onSelectMode).toHaveBeenCalledWith("authorized_fallback", sampleContinuity.policies[0], "builder");
    await user.click(screen.getByRole("button", { name: /^Resume checkpoint / }));
    expect(onResume).toHaveBeenCalledWith(sampleContinuity.checkpoints[0]);
    await user.click(screen.getByRole("button", { name: /^Abandon checkpoint / }));
    expect(onAbandon).not.toHaveBeenCalled();
    const abandonDialog = await screen.findByRole("dialog", { name: /Abandon checkpoint “ckpt-4f91a2”\?/ });
    await user.click(within(abandonDialog).getByRole("button", { name: "Abandon checkpoint" }));
    expect(onAbandon).toHaveBeenCalledWith(sampleContinuity.checkpoints[0]);
    await user.click(screen.getByRole("button", { name: /^Clear hold:/ }));
    expect(onClearHold).toHaveBeenCalledWith(sampleContinuity.activeHolds[0]);

    await user.click(screen.getByRole("button", { name: /^Inspect checkpoint / }));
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

    await user.click(screen.getAllByRole("button", { name: /^Revoke / })[2]!);
    expect(onRevoke).toHaveBeenCalledWith(sampleWorkspaces.grants[2]);
    await user.click(screen.getByRole("button", { name: "Take control: ws-1" }));
    expect(onTake).toHaveBeenCalledWith("ws-1");
    await user.click(screen.getByRole("button", { name: "Release control: ws-2" }));
    expect(onRelease).toHaveBeenCalledWith("ws-2");
  });

  it("renders RealityCompareCard side-by-side with No winner / Inconclusive and zero AI-preference copy", async () => {
    const user = userEvent.setup();
    const onCancel = vi.fn();
    const { container } = render(<RealityCompareCard run={sampleRealityRun} onCancelRun={onCancel} />);

    expect(screen.getByText("No winner · Inconclusive")).toBeVisible();
    expect(screen.getByText("Base rev a64ec80c")).toBeVisible();
    expect(screen.getByText("Same test suite")).toBeVisible();
    expect(screen.queryByText(/Fixture sha256/)).toBeNull();

    const table = screen.getByRole("table", { name: "Candidate comparison matrix" });
    expect(within(table).getByText("Pass · 8/8")).toBeVisible();
    expect(within(table).getByText("Fail · 7/8")).toBeVisible();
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

    await user.click(screen.getAllByRole("button", { name: /^Propose bounded repair:/ })[0]!);
    expect(onProposeRepair).toHaveBeenCalledWith(sampleMaintenance.features[1]);
    await user.click(screen.getAllByRole("button", { name: /^Pause watcher:/ })[0]!);
    expect(onToggleWatcher).toHaveBeenCalledWith(sampleMaintenance.features[0], false);
  });


});

it("loads the Activity receipts eagerly and clears them after a project change", async () => {
  const read = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
    const fixtures: Record<string, unknown> = {
      "/api/crew/projects/p1/briefing": sampleBriefing, "/api/crew/projects/p1/continuity": sampleContinuity, "/api/crew/projects/p1/profile": { project_id: "p1", roster: [{ id: "builder", enabled: true }] },
      "/api/crew/projects/p1/workspaces": sampleWorkspaces, "/api/crew/projects/p1/always-on": sampleAlwaysOn, "/api/crew/projects/p1/reality": { projectId: "p1", runs: [sampleRealityRun] }, "/api/crew/projects/p1/maintenance": sampleMaintenance,
    };
    if (method === "GET" && path in fixtures) return fixtures[path];
    throw new Error(`unexpected ${method} ${path}`);
  });
  const view = render(<ActivityRecords key="p1" projectId="p1" />);
  expect(await screen.findByText(/Watcher paused · Evidence preserved/)).toBeVisible();
  expect(read).toHaveBeenCalledWith("GET", "/api/crew/projects/p1/maintenance", undefined, expect.any(AbortSignal));
  expect(read).toHaveBeenCalledWith("GET", "/api/crew/projects/p1/always-on", undefined, expect.any(AbortSignal));
  view.rerender(<ActivityRecords key="p2" projectId="p2" />);
  expect(screen.queryByText(/Watcher paused · Evidence preserved/)).toBeNull();
});

it("wires Continuity fallback policy through the Continuity destination", async () => {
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
  render(<RecordDestination projectId="p1" destination="continuity" onBack={vi.fn()} />);
  await screen.findByText("Continuity paused · Pause for owner");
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

it("renders SecretGuard active and creates role grants", async () => {
  const user = userEvent.setup();
  const onCreateGrant = vi.fn().mockResolvedValue(false);
  const state: CrewWorkspacesState = {
    ...sampleWorkspaces,
    takeovers: [{ ...sampleWorkspaces.takeovers[0]!, secretInDom: true }],
  };
  render(<WorkspacesCard state={state} onCreateGrant={onCreateGrant} />);
  expect(screen.getByText("SecretGuard active")).toBeVisible();
  await user.type(screen.getByRole("textbox", { name: /App id/ }), "github");
  await user.selectOptions(screen.getByRole("combobox", { name: /Scope/ }), "write");
  await user.selectOptions(screen.getByRole("combobox", { name: /Role/ }), "frontend");
  await user.click(screen.getByRole("button", { name: "Create grant" }));
  expect(onCreateGrant).toHaveBeenCalledWith({
    role: "frontend", appId: "github", scope: "write", ttlSecs: 300n,
  });
  expect(screen.getByRole("textbox", { name: /App id/ })).toHaveValue("github");
  onCreateGrant.mockResolvedValueOnce(true);
  await user.click(screen.getByRole("button", { name: "Create grant" }));
  await waitFor(() => expect(screen.getByRole("textbox", { name: /App id/ })).toHaveValue(""));
});
it("wires workspace takeover leases, heartbeats, teardown and grants", async () => {
  vi.useFakeTimers();
  try {
    const request = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      if (method === "POST" && path.endsWith("/workspaces/ws-1/takeover")) {
        return {
          status: { workspaceId: "ws-1", active: true, epoch: 8n, viewerId: "person", secretInDom: false },
          leaseId: "lease-1",
        };
      }
      return {} as never;
    });
    const actions: Promise<unknown>[] = [];
    const view = render(
      <WorkspacesRecord
        projectId="p1"
        state={sampleWorkspaces}
        busy={false}
        write={(action) => { const pending = action(); actions.push(pending); return pending.then(() => true, () => false); }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Take control: ws-1" }));
    await act(async () => { await Promise.all(actions); });
    expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/workspaces/ws-1/takeover", { viewerId: "person" },);
    await act(async () => { vi.advanceTimersByTime(20_000); });
    expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/workspaces/ws-1/takeover/heartbeat", { leaseId: "lease-1" },);
    view.rerender(
      <WorkspacesRecord
        projectId="p1"
        state={{
          ...sampleWorkspaces,
          takeovers: [
            { ...sampleWorkspaces.takeovers[0]!, active: true, viewerId: "person" },
            sampleWorkspaces.takeovers[1]!,
          ],
        }}
        busy={false}
        write={(action) => { const pending = action(); actions.push(pending); return pending.then(() => true, () => false); }}
      />,
    );
    const actionsBefore = actions.length;
    fireEvent.click(screen.getByRole("button", { name: "Release control: ws-1" }));
    await act(async () => { await Promise.all(actions.slice(actionsBefore)); });
    expect(request).toHaveBeenCalledWith("DELETE", "/api/crew/projects/p1/workspaces/ws-1/takeover", { leaseId: "lease-1" },);
    const actionsBeforeTeardown = actions.length;
    fireEvent.click(screen.getAllByRole("button", { name: /^Teardown / })[0]!);
    await act(async () => { await Promise.all(actions.slice(actionsBeforeTeardown)); });
    expect(request).toHaveBeenCalledWith("DELETE", "/api/crew/projects/p1/workspaces/ws-1");
  } finally {
    vi.useRealTimers();
  }
});
function captureHeartbeatIntervals(): Array<() => void> {
  const timers: Array<() => void> = [];
  const realInterval = window.setInterval.bind(window);
  vi.spyOn(window, "setInterval").mockImplementation(((handler: TimerHandler, ms?: number, ...rest: unknown[]) => {
    if (ms === 20_000) {
      timers.push(handler as () => void);
      return 1;
    }
    return realInterval(handler, ms, ...rest);
  }) as typeof window.setInterval);
  return timers;
}

it("restores a persisted takeover lease in the Workspace destination after reload and can release it", async () => {
  sessionStorage.setItem("orbyn.crew.takeover.p1", JSON.stringify({ "ws-1": "lease-restored" }));
  const timers = captureHeartbeatIntervals();
  const request = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
    if (method === "GET" && path === "/api/crew/projects/p1/workspaces") return sampleWorkspaces;
    return {} as never;
  });
  const view = render(<RecordDestination projectId="p1" destination="workspace" onBack={vi.fn()} />);
  await screen.findByText("Browser control · Epoch 7");
  await waitFor(() => expect(timers.length).toBeGreaterThan(0));
  await act(async () => { timers[timers.length - 1]!(); });
  await waitFor(() => expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/workspaces/ws-1/takeover/heartbeat", { leaseId: "lease-restored" }));
  view.unmount();
  await waitFor(() => expect(request).toHaveBeenCalledWith("DELETE", "/api/crew/projects/p1/workspaces/ws-1/takeover", { leaseId: "lease-restored" }));
  expect(sessionStorage.getItem("orbyn.crew.takeover.p1")).toBeNull();
  sessionStorage.clear();
});
it("keeps takeover heartbeats in the Workspace destination and releases on unmount", async () => {
  const user = userEvent.setup();
  const heartbeatTimers = captureHeartbeatIntervals();
  const request = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
    if (method === "GET" && path === "/api/crew/projects/p1/workspaces") return sampleWorkspaces;
    if (method === "POST" && path.endsWith("/workspaces/ws-1/takeover")) {
      return { status: { workspaceId: "ws-1", active: true, epoch: 8n, viewerId: "person", secretInDom: false }, leaseId: "lease-1" };
    }
    if (method === "POST" && path.endsWith("/takeover/heartbeat")) {
      return { workspaceId: "ws-1", active: true, epoch: 8n, viewerId: "person", secretInDom: false };
    }
    return {} as never;
  });
  const view = render(<RecordDestination projectId="p1" destination="workspace" onBack={vi.fn()} />);
  await screen.findByText("Browser control · Epoch 7");
  await user.click(screen.getByRole("button", { name: "Take control: ws-1" }));
  await waitFor(() => expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/workspaces/ws-1/takeover", { viewerId: "person" }));
  expect(heartbeatTimers.length).toBeGreaterThan(0);
  await act(async () => { heartbeatTimers[heartbeatTimers.length - 1]!(); });
  await waitFor(() => expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/workspaces/ws-1/takeover/heartbeat", { leaseId: "lease-1" }));
  view.unmount();
  await waitFor(() => expect(request).toHaveBeenCalledWith("DELETE", "/api/crew/projects/p1/workspaces/ws-1/takeover", { leaseId: "lease-1" }));
});
it("renders Always-On observations and runner leases and dismisses observations", async () => {
  const user = userEvent.setup();
  const onDismiss = vi.fn();
  render(<AlwaysOnCard state={sampleAlwaysOn} onDismissObservation={onDismiss} />);
  expect(screen.getByText("CI failure")).toBeVisible();
  expect(screen.getByText("Unit test failed")).toBeVisible();
  expect(screen.getByText("step-watch")).toBeVisible();
  expect(screen.getByText("laptop-mac")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Dismiss CI failure: Unit test failed" }));
  expect(onDismiss).toHaveBeenCalledWith(sampleAlwaysOn.observations[0]);
});

it("loads Always-On inline and dismisses the observation from the receipt", async () => {
  const user = userEvent.setup();
  let dismissed = false;
  const request = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
    if (method === "GET" && path === "/api/crew/projects/p1/always-on") {
      return dismissed ? { ...sampleAlwaysOn, observations: sampleAlwaysOn.observations.map((o) => ({ ...o, status: "dismissed" as const })) } : sampleAlwaysOn;
    }
    if (method === "POST" && path === "/api/crew/projects/p1/always-on/observations/obs-1/dismiss") {
      dismissed = true;
      return { ...sampleAlwaysOn.observations[0], status: "dismissed" };
    }
    throw new Error(`unexpected ${method} ${path}`);
  });
  render(<ActivityRecords projectId="p1" />);
  await screen.findByText(/1 open observation · 1 active runner/);
  await user.click(screen.getByRole("button", { name: "Dismiss" }));
  await waitFor(() => expect(request).toHaveBeenCalledWith(
    "POST",
    "/api/crew/projects/p1/always-on/observations/obs-1/dismiss",
  ));
  await screen.findByText(/0 open observations · 1 active runner/);
});

it("clears a failed write after the project record reload succeeds", async () => {
  const user = userEvent.setup();
  let gets = 0;
  let resolveReload: (value: CrewMaintenanceState) => void = () => {};
  const reload = new Promise<CrewMaintenanceState>((resolve) => { resolveReload = resolve; });
  vi.spyOn(client, "request").mockImplementation(async (method, path) => {
    if (method === "GET" && path === "/api/crew/projects/p1/maintenance") {
      gets += 1;
      return gets === 1 ? sampleMaintenance : reload;
    }
    if (method === "POST" && path.includes("/maintenance/features/feat-1/watcher")) {
      throw new Error("write failed");
    }
    return {} as never;
  });
  render(<RecordDestination projectId="p1" destination="feature-health" onBack={vi.fn()} />);
  await screen.findByText("Workspace theme persistence");
  await user.click(screen.getAllByRole("button", { name: /^Pause watcher:/ })[0]!);
  expect(await screen.findByRole("alert")).toHaveTextContent("Could not update watcher.");
  await user.click(screen.getByRole("button", { name: "Retry" }));
  await act(async () => { resolveReload(sampleMaintenance); });
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(await screen.findByText("Workspace theme persistence")).toBeVisible();
});

it("loads the While you were away destination on mount", async () => {
  const read = vi.spyOn(client, "request").mockResolvedValue(sampleBriefing);
  render(<ProjectReturnBriefing projectId="p1" />);
  expect(await screen.findByRole("region", { name: "Return Briefing" })).toBeVisible();
  expect(read).toHaveBeenCalledExactlyOnceWith("GET", "/api/crew/projects/p1/briefing", undefined, expect.any(AbortSignal));
});

it("skips local takeover storage, heartbeats, and unmount release when an external takeover controller is provided", () => {
  vi.useFakeTimers();
  try {
    sessionStorage.setItem("orbyn.crew.takeover.p1", JSON.stringify({ "ws-1": "lease-ext" }));
    const request = vi.spyOn(client, "request").mockResolvedValue({} as never);
    const external = { take: vi.fn(), release: vi.fn(), teardown: vi.fn() };
    const view = render(
      <WorkspacesRecord
        projectId="p1"
        state={sampleWorkspaces}
        busy={false}
        write={async () => true}
        takeover={external}
      />,
    );
    act(() => { vi.advanceTimersByTime(40_000); });
    view.unmount();
    expect(request).not.toHaveBeenCalled();
    expect(sessionStorage.getItem("orbyn.crew.takeover.p1")).toBe(JSON.stringify({ "ws-1": "lease-ext" }));
  } finally {
    vi.useRealTimers();
  }
});
