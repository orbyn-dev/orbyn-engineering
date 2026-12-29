import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import { ActivityRecords } from "./ActivityRecords";
import {
  FeatureHealthCard,
  ProjectReturnBriefing,
  RealityCompareCard,
  ReturnBriefingCard,
  clearProviderHold,
  crewNextGenApi,
  getBriefing,
  hasBriefingContent,
  resumeCheckpoint,
  revokeRoleGrant,
  validatePathSegment,
} from "./index";

afterEach(() => {
  vi.restoreAllMocks();
});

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

const sampleMaintenance: CrewMaintenanceState = {
  projectId: "p1",
  features: [
    { id: "feat-1", projectId: "p1", featureKey: "theme-persistence", title: "Workspace theme persistence", healthState: "verified", boundDecisionIds: ["dec-1"], boundCheckIds: ["chk-1"], boundPaths: ["src/theme.ts"], boundDesignFrames: [], repairAttemptsForRev: 0, watcherEnabled: true, createdAt: TS, updatedAt: TS },
    { id: "feat-2", projectId: "p1", featureKey: "offline-recovery", title: "Offline restart recovery", healthState: "at_risk", boundDecisionIds: [], boundCheckIds: [], boundPaths: [], boundDesignFrames: [], repairAttemptsForRev: 0, watcherEnabled: false, createdAt: TS, updatedAt: TS },
  ],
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

  it("batches the bulk watcher toggle into one request callback", async () => {
    const user = userEvent.setup();
    const onToggleAllWatchers = vi.fn();
    const onToggleWatcher = vi.fn();
    render(
      <FeatureHealthCard
        state={sampleMaintenance}
        onToggleWatcher={onToggleWatcher}
        onToggleAllWatchers={onToggleAllWatchers}
      />,
    );
    await user.click(screen.getByRole("checkbox", { name: "Pause watcher" }));
    expect(onToggleAllWatchers).toHaveBeenCalledExactlyOnceWith(false);
    expect(onToggleWatcher).not.toHaveBeenCalled();
    const paused = screen.getByRole("status", { name: "Watcher paused" });
    await user.click(within(paused).getByRole("button", { name: "Resume watcher" }));
    expect(onToggleAllWatchers).toHaveBeenLastCalledWith(true);
  });

  it("restores keyboard focus to the Pause watcher checkbox after an async disable cycle unless focus moved elsewhere", async () => {
    const user = userEvent.setup();
    const pausedState: CrewMaintenanceState = {
      ...sampleMaintenance,
      features: sampleMaintenance.features.map((feature) => ({ ...feature, watcherEnabled: false })),
    };

    const { rerender } = render(
      <>
        <FeatureHealthCard state={sampleMaintenance} disabled={false} onToggleAllWatchers={vi.fn()} />
        <button type="button">Outside control</button>
      </>,
    );

    const checkbox = screen.getByRole("checkbox", { name: "Pause watcher" });
    checkbox.focus();
    expect(checkbox).toHaveFocus();
    await user.keyboard(" ");

    // Async save disables the checkbox; real browsers drop focus to document.body (jsdom does not auto-blur on disabled).
    checkbox.blur();
    rerender(
      <>
        <FeatureHealthCard state={sampleMaintenance} disabled={true} onToggleAllWatchers={vi.fn()} />
        <button type="button">Outside control</button>
      </>,
    );
    expect(checkbox).toBeDisabled();
    expect(document.activeElement).toBe(document.body);

    // Once the save completes and re-enables the checkbox, focus returns to it.
    rerender(
      <>
        <FeatureHealthCard state={pausedState} disabled={false} onToggleAllWatchers={vi.fn()} />
        <button type="button">Outside control</button>
      </>,
    );
    expect(checkbox).toHaveFocus();

    // Toggling again, then deliberately moving focus elsewhere while disabled, must NOT steal focus back.
    await user.keyboard(" ");
    rerender(
      <>
        <FeatureHealthCard state={pausedState} disabled={true} onToggleAllWatchers={vi.fn()} />
        <button type="button">Outside control</button>
      </>,
    );
    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    expect(outside).toHaveFocus();

    rerender(
      <>
        <FeatureHealthCard state={sampleMaintenance} disabled={false} onToggleAllWatchers={vi.fn()} />
        <button type="button">Outside control</button>
      </>,
    );
    expect(outside).toHaveFocus();
  });

  it("restores focus to the Pause watcher checkbox when an async save rejects with allPaused unchanged", async () => {
    const user = userEvent.setup();
    const { rerender } = render(
      <FeatureHealthCard state={sampleMaintenance} disabled={false} onToggleAllWatchers={vi.fn()} />,
    );

    const checkbox = screen.getByRole("checkbox", { name: "Pause watcher" });
    checkbox.focus();
    await user.keyboard(" ");
    checkbox.blur();

    // Save enters busy/disabled state, then rejects so disabled returns to false with unchanged state.
    rerender(<FeatureHealthCard state={sampleMaintenance} disabled={true} onToggleAllWatchers={vi.fn()} />);
    expect(checkbox).toBeDisabled();
    expect(document.activeElement).toBe(document.body);

    rerender(<FeatureHealthCard state={sampleMaintenance} disabled={false} onToggleAllWatchers={vi.fn()} />);
    expect(checkbox).not.toBeDisabled();
    expect(checkbox).toHaveFocus();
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
    await api.setAllFeatureWatchers({ enabled: true });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/maintenance/watcher",
      { enabled: true },
    );
    await api.requestFeatureRepair("feat-2", { revision: "rev-1" });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/maintenance/features/feat-2/repair",
      { revision: "rev-1" },
    );
    await api.bindRealityComparison("real-1", {
      comparisonId: "cmp-1",
      candidateMap: [{ comparisonCandidateId: "a", realityCandidateId: "cand-a" }],
    });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/reality/real-1/bind",
      { comparisonId: "cmp-1", candidateMap: [{ comparisonCandidateId: "a", realityCandidateId: "cand-a" }] },
    );
    await api.importRealityMeasurements("real-1", { comparisonId: "cmp-1" });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/reality/real-1/import",
      { comparisonId: "cmp-1" },
    );
    await api.approveRoutineChain("rt-1", { sourceRevision: "rev-1" });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/routines/rt-1/approve",
      { sourceRevision: "rev-1" },
    );
    await api.heartbeatWorkspaceControl("ws-1", { leaseId: "lease-1" });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/workspaces/ws-1/takeover/heartbeat",
      { leaseId: "lease-1" },
    );
    await api.createRoleGrant({ role: "qa", appId: "github", scope: "read", ttlSecs: 60n });
    expect(spy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/proj-1/workspaces/grants",
      { role: "qa", appId: "github", scope: "read", ttlSecs: 60 },
    );
  });

it("approves a paused routine from the Activity briefing through the Person route", async () => {
  const user = userEvent.setup();
  const calls: Array<[string, string, unknown]> = [];
  vi.spyOn(client, "request").mockImplementation(((method: string, url: string, body?: unknown) => {
    calls.push([method, url, body]);
    return Promise.resolve(method === "POST" ? {} : sampleBriefing);
  }) as never);
  render(<ProjectReturnBriefing projectId="p1" />);
  await screen.findByRole("region", { name: "Return Briefing" });
  await user.click(screen.getByRole("button", { name: "Approve next step for Deploy staging preview" }));
  await waitFor(() => expect(calls).toContainEqual([
    "POST", "/api/crew/projects/p1/routines/rt-1/approve", { sourceRevision: "rev-1" },
  ]));
});

it("UX-325: emits status confirmation, restores focus when approve unmounts, refreshes ActivityRecords, and preserves historical text", async () => {
  const user = userEvent.setup();
  let approved = false;
  const onBriefingChanged = vi.fn();
  const empty: Record<string, unknown> = {
    "/api/crew/projects/p1/continuity": { projectId: "p1", checkpoints: [], activeHolds: [], policies: [] },
    "/api/crew/projects/p1/profile": { project_id: "p1", roster: [] },
    "/api/crew/projects/p1/workspaces": { projectId: "p1", workspaces: [], grants: [], takeovers: [] },
    "/api/crew/projects/p1/always-on": { projectId: "p1", observations: [], runnerLeases: [] },
    "/api/crew/projects/p1/reality": { projectId: "p1", runs: [] },
    "/api/crew/projects/p1/maintenance": { projectId: "p1", features: [] },
  };
  vi.spyOn(client, "request").mockImplementation(async (method, url) => {
    if (method === "GET" && url === "/api/crew/projects/p1/briefing") {
      return {
        ...sampleBriefing,
        unresolvedBlockers: [{ id: "blk-1", source: "routine", title: "Approval needed", summary: "Historical pause record from earlier run.", severity: "warn", updatedAt: TS }],
        pausedRoutineReceipts: approved ? [] : sampleBriefing.pausedRoutineReceipts,
      };
    }
    if (method === "POST" && url === "/api/crew/projects/p1/routines/rt-1/approve") { approved = true; return {}; }
    if (method === "GET" && url in empty) return empty[url];
    throw new Error(`unexpected ${method} ${url}`);
  });

  render(<><ActivityRecords projectId="p1" /><ProjectReturnBriefing projectId="p1" onBriefingChanged={onBriefingChanged} /></>);
  expect(await screen.findByText(/1 blocker · 1 approval needed/)).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "Approve next step for Deploy staging preview" }));

  const status = await screen.findByTestId("routine-approval-status");
  expect(status).toHaveAttribute("role", "status");
  expect(status).toHaveTextContent("Approved next step for Deploy staging preview.");
  await waitFor(() => expect(screen.queryByRole("button", { name: "Approve next step for Deploy staging preview" })).toBeNull());
  await waitFor(() => expect(status).toHaveFocus());
  expect(screen.getByText(/Approval needed: Historical pause record from earlier run\./)).toBeVisible();
  expect(onBriefingChanged).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(screen.queryByText(/1 approval needed/)).toBeNull());
  expect(within(screen.getByRole("region", { name: "Project records" })).getByText(/1 blocker/)).toBeVisible();
});

it("UX-325: reports rejection with alert without false confirmation and never steals external focus", async () => {
  const user = userEvent.setup();
  let failApprove = true, approved = false;
  let releaseApprove!: () => void;
  const gate = new Promise<void>((resolve) => { releaseApprove = resolve; });
  const onBriefingChanged = vi.fn();
  vi.spyOn(client, "request").mockImplementation(async (method, url) => {
    if (method === "GET" && url === "/api/crew/projects/p1/briefing") {
      return { ...sampleBriefing, pausedRoutineReceipts: approved ? [] : sampleBriefing.pausedRoutineReceipts };
    }
    if (method === "POST" && url === "/api/crew/projects/p1/routines/rt-1/approve") {
      if (failApprove) throw new Error("approval rejected");
      await gate; approved = true; return {};
    }
    throw new Error(`unexpected ${method} ${url}`);
  });

  render(<><button type="button">Outside control</button><ProjectReturnBriefing projectId="p1" onBriefingChanged={onBriefingChanged} /></>);
  await user.click(await screen.findByRole("button", { name: "Approve next step for Deploy staging preview" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Could not approve routine.");
  expect(screen.queryByTestId("routine-approval-status")).toBeNull();
  expect(onBriefingChanged).not.toHaveBeenCalled();

  failApprove = false;
  await user.click(screen.getByRole("button", { name: "Approve next step for Deploy staging preview" }));
  const outside = screen.getByRole("button", { name: "Outside control" });
  outside.focus();
  await act(async () => { releaseApprove(); });
  expect(await screen.findByTestId("routine-approval-status")).toHaveTextContent("Approved next step for Deploy staging preview.");
  await waitFor(() => expect(screen.queryByRole("button", { name: "Approve next step for Deploy staging preview" })).toBeNull());
  expect(outside).toHaveFocus();
});

  it("registers a feature watcher from the inline form", async () => {
    const user = userEvent.setup();
    const onRegisterFeature = vi.fn();
    render(<FeatureHealthCard state={{ projectId: "p1", features: [] }} onRegisterFeature={onRegisterFeature} />);
    await user.click(screen.getByText("Register feature"));
    await user.type(screen.getByLabelText("Feature key"), "csv-export");
    await user.type(screen.getByLabelText("Title"), "Invoice CSV export");
    await user.type(screen.getByLabelText("Bound paths"), "export/csv.ts");
    await user.type(screen.getByLabelText("Bound design frames"), "crew-activity");
    await user.click(screen.getByRole("button", { name: "Register watcher" }));
    expect(onRegisterFeature).toHaveBeenCalledWith({
      featureKey: "csv-export",
      title: "Invoice CSV export",
      boundDecisionIds: [],
      boundCheckIds: [],
      boundPaths: ["export/csv.ts"],
      boundDesignFrames: ["crew-activity"],
    });
  });

  it("preserves register-feature inputs when the async write fails and resets after it succeeds", async () => {
    const user = userEvent.setup();
    const onRegisterFeature = vi.fn()
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true);
    render(<FeatureHealthCard state={{ projectId: "p1", features: [] }} onRegisterFeature={onRegisterFeature} />);
    await user.click(screen.getByText("Register feature"));
    await user.type(screen.getByLabelText("Feature key"), "csv-export");
    await user.type(screen.getByLabelText("Title"), "Invoice CSV export");

    await user.click(screen.getByRole("button", { name: "Register watcher" }));
    await waitFor(() => expect(onRegisterFeature).toHaveBeenCalledTimes(1));
    expect(screen.getByLabelText("Feature key")).toHaveValue("csv-export");
    expect(screen.getByLabelText("Title")).toHaveValue("Invoice CSV export");

    await user.click(screen.getByRole("button", { name: "Register watcher" }));
    await waitFor(() => expect(screen.getByLabelText("Feature key")).toHaveValue(""));
    expect(screen.getByLabelText("Title")).toHaveValue("");
  });

  it("blocks duplicate same-tick submits while a feature registration write is in flight", async () => {
    const user = userEvent.setup();
    let finish!: (ok: boolean) => void;
    const onRegisterFeature = vi.fn(
      () => new Promise<boolean>((resolve) => { finish = resolve; }),
    );
    render(<FeatureHealthCard state={{ projectId: "p1", features: [] }} onRegisterFeature={onRegisterFeature} />);
    await user.click(screen.getByText("Register feature"));
    await user.type(screen.getByLabelText("Feature key"), "csv-export");
    await user.type(screen.getByLabelText("Title"), "Invoice CSV export");

    const form = screen.getByRole("form", { name: "Register feature watcher" });
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(onRegisterFeature).toHaveBeenCalledTimes(1);

    finish(true);
    await waitFor(() => expect(screen.getByLabelText("Feature key")).toHaveValue(""));
  });

it("uses the configured bounds and ignores optional checks in the hard gate count", () => {
  const run: CrewRealityRun = {
    ...sampleRealityRun,
    criteria: { ...sampleRealityRun.criteria, requireOfflineCompatible: false, requireAccessibilityPassed: false },
    candidates: sampleRealityRun.candidates.map((candidate, index) => ({
      ...candidate, offlineCompatible: false, accessibilityPassed: false,
      latencyP95Ms: index ? 51 : 50, memoryPeakMb: index ? 201 : 200,
    })),
  };
  render(<RealityCompareCard run={run} />);
  const gates = screen.getByRole("row", { name: /Hard gates/ });
  expect(within(gates).getByText("Pass · 6/6")).toBeVisible();
  expect(within(gates).getByText("Fail · 4/6")).toBeVisible();
});

it("never reports success with missing required measurements or a failed evaluation", () => {
  const [sample] = sampleRealityRun.candidates;
  render(<RealityCompareCard run={{ ...sampleRealityRun, candidates: [
    { ...sample!, latencyP95Ms: undefined, memoryPeakMb: undefined },
    { ...sample!, id: "failed", status: "failed" },
  ] }} />);
  const gates = screen.getByRole("row", { name: /Hard gates/ });
  expect(gates).not.toHaveTextContent("Pass");
  expect(gates).toHaveTextContent("Fail · 6/8");
  expect(gates).toHaveTextContent("Failed");
});

it.each([["queued", "Queued"], ["running", "Running"], ["timed_out", "Timed out"], ["cancelled", "Cancelled"]] as const)(
  "shows %s instead of grading incomplete evidence",
  (status, label) => {
    const candidates = sampleRealityRun.candidates.map((candidate) => ({ ...candidate, status }));
    render(<RealityCompareCard run={{ ...sampleRealityRun, candidates }} />);
    expect(screen.getByText("No winner · Inconclusive")).toBeVisible();
    const gates = screen.getByRole("row", { name: /Hard gates/ });
    expect(within(gates).getAllByText(label)).toHaveLength(2);
    expect(gates).not.toHaveTextContent(/Pass|Fail/);
  },
);

it("UX-515: requires confirmation before deleting a saved routine, restores focus on Cancel/Escape, and recovers from failure", async () => {
  const user = userEvent.setup();
  let deleted = false;
  let failDelete = true;
  const deleteCalls: string[] = [];
  const onBriefingChanged = vi.fn();

  vi.spyOn(client, "request").mockImplementation(async (method, url) => {
    if (method === "GET" && url === "/api/crew/projects/p1/briefing") {
      return {
        ...sampleBriefing,
        routines: deleted ? [] : sampleBriefing.routines,
        pausedRoutineReceipts: deleted ? [] : sampleBriefing.pausedRoutineReceipts,
      };
    }
    if (method === "DELETE" && url === "/api/crew/projects/p1/routines/rt-1") {
      deleteCalls.push(url);
      if (failDelete) throw new Error("delete failed");
      deleted = true;
      return null;
    }
    throw new Error(`unexpected ${method} ${url}`);
  });

  render(<ProjectReturnBriefing projectId="p1" onBriefingChanged={onBriefingChanged} />);
  const trigger = await screen.findByRole("button", { name: "Delete routine Deploy staging preview" });
  expect(screen.queryByRole("button", { name: /Stop routine/ })).toBeNull();

  // Opening confirmation does not issue DELETE and focuses Cancel first.
  await user.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: /Delete routine “Deploy staging preview”\?/ });
  expect(dialog).toHaveTextContent(/permanently removes the saved routine/i);
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  expect(deleteCalls).toHaveLength(0);

  // Cancel preserves the paused card, issues zero DELETE requests, and returns focus to trigger.
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(deleteCalls).toHaveLength(0);
  expect(screen.getByText("Routine chain paused · Approval needed")).toBeVisible();
  await waitFor(() => expect(trigger).toHaveFocus());

  // Failed DELETE shows alert inside the dialog, keeps routine intact, and allows retry after recovery.
  await user.click(trigger);
  const retryDialog = await screen.findByRole("dialog", { name: /Delete routine “Deploy staging preview”\?/ });
  await user.click(within(retryDialog).getByRole("button", { name: "Delete routine" }));
  expect(await within(retryDialog).findByRole("alert")).toHaveTextContent("Could not delete routine.");
  expect(screen.queryByTestId("routine-approval-status")).toBeNull();
  expect(onBriefingChanged).not.toHaveBeenCalled();

  failDelete = false;
  await user.click(within(retryDialog).getByRole("button", { name: "Delete routine" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  const status = await screen.findByTestId("routine-approval-status");
  expect(status).toHaveTextContent("Deleted routine Deploy staging preview.");
  await waitFor(() => expect(screen.queryByRole("button", { name: "Delete routine Deploy staging preview" })).toBeNull());
  await waitFor(() => expect(status).toHaveFocus());
  expect(onBriefingChanged).toHaveBeenCalledTimes(1);
});
