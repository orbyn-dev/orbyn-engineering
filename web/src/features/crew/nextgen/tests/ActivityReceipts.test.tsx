import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import type { AlwaysOnState } from "../../../../generated/AlwaysOnState";
import type { CrewContinuityState } from "../../../../generated/CrewContinuityState";
import type { CrewDecisionProject } from "../../../../generated/CrewDecisionProject";
import type { CrewMaintenanceState } from "../../../../generated/CrewMaintenanceState";
import type { CrewRealityProject } from "../../../../generated/CrewRealityProject";
import type { CrewReturnBriefing } from "../../../../generated/CrewReturnBriefing";
import type { CrewWorkerCheckpoint } from "../../../../generated/CrewWorkerCheckpoint";
import type { CrewWorkspacesState } from "../../../../generated/CrewWorkspacesState";
import { ActivityRecords, RecordDestination } from "../ActivityRecords";
afterEach(() => { vi.restoreAllMocks(); });
const briefing = (over: Partial<CrewReturnBriefing> = {}): CrewReturnBriefing => ({
  projectId: "p1", unresolvedBlockers: [{ id: "b1", title: "Approval needed" }], decisionsNeedingAttention: [{ id: "d1", title: "Theme rule" }], routines: [{ id: "rt-1" }], pausedRoutineReceipts: [{ routineId: "rt-1", status: "paused_for_approval" }], pausedCheckpoints: [], discoveredRegressions: [], verifiedOutcomes: [], recommendedNextActions: [], ...over,
} as unknown as CrewReturnBriefing);
const checkpoint = (status: CrewWorkerCheckpoint["status"] = "paused_for_owner"): CrewWorkerCheckpoint => ({ id: "ckpt-restart", objective: "Export invoices", interruptionReason: "Builder paused after a provider disconnect", status } as unknown as CrewWorkerCheckpoint);
const continuity = (over: Partial<CrewContinuityState> = {}): CrewContinuityState => ({ projectId: "p1", checkpoints: [checkpoint()], activeHolds: [], policies: [{ mode: "strict" }], ...over } as unknown as CrewContinuityState);
const workspaces = (over: Partial<CrewWorkspacesState> = {}): CrewWorkspacesState => ({
  projectId: "p1", workspaces: [{ status: "active" }], grants: [{ scope: "read" }], takeovers: [{ active: false }], ...over,
} as unknown as CrewWorkspacesState);
const alwaysOn = (over: Partial<AlwaysOnState> = {}): AlwaysOnState => ({
  projectId: "p1", observations: [{ id: "obs-1", kind: "design_drift", revision: "e7d03bb", status: "open" }], runnerLeases: [{}], ...over,
} as unknown as AlwaysOnState);
const reality = (over: Partial<CrewRealityProject> = {}): CrewRealityProject => ({
  projectId: "p1", runs: [{ status: "no_winner", baseRevision: "a41c9e2", fixtureDigest: "fixture-e421c7", candidates: [{}, {}] }], ...over,
} as unknown as CrewRealityProject);
const maintenance = (over: Partial<CrewMaintenanceState> = {}): CrewMaintenanceState => ({
  projectId: "p1", features: (["verified", "at_risk", "invalidated", "restored"] as const).map((healthState) => ({ healthState, watcherEnabled: true, boundDecisionIds: ["dec-theme"], boundCheckIds: ["chk-pref"] })), ...over,
} as unknown as CrewMaintenanceState);
type Handler = (method: string, path: string, body?: unknown) => Promise<unknown> | unknown;
const defaults: Record<string, Handler> = {
  "GET /api/crew/projects/p1/briefing": () => briefing(), "GET /api/crew/projects/p1/continuity": () => continuity(), "GET /api/crew/projects/p1/profile": () => ({ project_id: "p1", roster: [{ id: "builder", enabled: true }] }),
  "GET /api/crew/projects/p1/workspaces": () => workspaces(), "GET /api/crew/projects/p1/always-on": () => alwaysOn(), "GET /api/crew/projects/p1/reality": () => reality(), "GET /api/crew/projects/p1/maintenance": () => maintenance(),
};
function mockApi(overrides: Record<string, Handler> = {}) {
  const handlers = { ...defaults, ...overrides };
  return vi.spyOn(client, "request").mockImplementation(async (method, path, body) => {
    const handler = handlers[`${method} ${path}`];
    if (!handler) throw new Error(`unexpected ${method} ${path}`);
    return await handler(method, path, body);
  });
}
describe("inline Activity receipts", () => {
  it("renders six inline receipts with visible summaries and no closed disclosures", async () => {
    mockApi();
    render(<ActivityRecords projectId="p1" />);
    const region = screen.getByRole("region", { name: "Project records" });
    expect(await screen.findByText(/1 blocker · 1 challenged decision · 1 approval needed/)).toBeVisible();
    for (const text of [
      /Builder paused after a provider disconnect/, /1 workspace · 1 grant · browser control idle/, /1 open observation · 1 active runner/,
      /No winner · Inconclusive/, /1 at risk · 1 invalidated · 1 restored/,
    ]) expect(screen.getByText(text)).toBeVisible();
    expect(within(region).getAllByRole("listitem")).toHaveLength(6);
    expect(region.querySelectorAll("details")).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Review while you were away" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Resume" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeVisible();
    expect(screen.getAllByRole("button", { name: /^Open .* detail$/ })).toHaveLength(5);
  });
  it("shows loading receipts and clears the previous project's values before refetching", async () => {
    let releaseP1!: () => void;
    const pendingP1 = new Promise<void>((resolve) => { releaseP1 = resolve; });
    vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      if (path.startsWith("/api/crew/projects/p1/")) {
        await pendingP1;
        const handler = defaults[`${method} ${path}`];
        if (!handler) throw new Error(`unexpected ${method} ${path}`);
        return await handler(method, path);
      }
      return new Promise(() => undefined);
    });
    const view = render(<ActivityRecords projectId="p1" />);
    expect(screen.getAllByRole("listitem")).toHaveLength(6);
    expect(screen.getAllByRole("listitem").every((row) => row.getAttribute("data-state") === "loading")).toBe(true);
    expect(screen.getAllByRole("status")).toHaveLength(6);
    await act(async () => { releaseP1(); });
    expect(await screen.findByText(/1 at risk · 1 invalidated · 1 restored/)).toBeVisible();
    view.rerender(<ActivityRecords key="p2" projectId="p2" />);
    expect(screen.queryByText(/1 at risk · 1 invalidated · 1 restored/)).toBeNull();
    expect(screen.getAllByRole("listitem").every((row) => row.getAttribute("data-state") === "loading")).toBe(true);
  });
  it("shows an error receipt with Retry and no stale value until the record loads", async () => {
    const user = userEvent.setup();
    let attempts = 0;
    mockApi({
      "GET /api/crew/projects/p1/continuity": () => {
        attempts += 1;
        return attempts === 1 ? Promise.reject(new Error("offline")) : continuity();
      },
    });
    render(<ActivityRecords projectId="p1" />);
    const alert = await screen.findByRole("alert"); const row = alert.closest("[data-record='continuity']") as HTMLElement;
    expect(row).toHaveAttribute("data-state", "error");
    expect(row).toHaveTextContent("Could not refresh continuity.");
    expect(row).not.toHaveTextContent("Builder paused");
    await user.click(within(row).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(/Builder paused after a provider disconnect/)).toBeVisible();
    expect(screen.queryByText(/Could not refresh continuity/)).toBeNull();
    expect(attempts).toBe(2);
  });
  it("renders empty receipt copy without stale summaries", async () => {
    mockApi({
      "GET /api/crew/projects/p1/briefing": () => briefing({ unresolvedBlockers: [], decisionsNeedingAttention: [], pausedRoutineReceipts: [] }),
      "GET /api/crew/projects/p1/continuity": () => continuity({ checkpoints: [], activeHolds: [] }),
      "GET /api/crew/projects/p1/workspaces": () => workspaces({ workspaces: [], grants: [], takeovers: [] }),
      "GET /api/crew/projects/p1/always-on": () => alwaysOn({ observations: [], runnerLeases: [] }),
      "GET /api/crew/projects/p1/reality": () => ({ projectId: "p1", runs: [] }),
      "GET /api/crew/projects/p1/maintenance": () => ({ projectId: "p1", features: [] }),
    });
    render(<ActivityRecords projectId="p1" />);
    for (const text of [
      /No updates yet\./, /No paused checkpoints/, /No active workspaces or grants/, /0 open observations · 0 active runners/,
      /No comparisons yet\./, /No maintained features registered for this project yet\./,
    ]) expect(await screen.findByText(text)).toBeVisible();
    expect(screen.getAllByRole("listitem").every((row) => row.getAttribute("data-state") === "empty")).toBe(true);
  });
  it("counts paused checkpoints and regressions as while-away updates", async () => {
    mockApi({ "GET /api/crew/projects/p1/briefing": () => briefing({ unresolvedBlockers: [], decisionsNeedingAttention: [], pausedRoutineReceipts: [], pausedCheckpoints: [{ id: "c1" } as never], discoveredRegressions: [{ id: "r1" } as never] }) });
    render(<ActivityRecords projectId="p1" />);
    const row = (await screen.findByText(/1 paused checkpoint · 1 regression/)).closest("[data-record='while-away']") as HTMLElement;
    expect(row).toHaveAttribute("data-state", "ready"); expect(screen.queryByText(/No updates yet\./)).toBeNull();
  });
  it("disables only the action in flight and refreshes Always-On after Dismiss", async () => {
    const user = userEvent.setup();
    let dismissed = false; let releaseDismiss!: () => void;
    const pendingDismiss = new Promise<void>((resolve) => { releaseDismiss = resolve; });
    mockApi({
      "GET /api/crew/projects/p1/always-on": () => dismissed
        ? alwaysOn({ observations: alwaysOn().observations.map((observation) => ({ ...observation, status: "dismissed" as const })) })
        : alwaysOn(),
      "POST /api/crew/projects/p1/always-on/observations/obs-1/dismiss": async () => {
        await pendingDismiss;
        dismissed = true;
        return { ...alwaysOn().observations[0]!, status: "dismissed" };
      },
    });
    render(<ActivityRecords projectId="p1" />);
    await screen.findByText(/1 open observation · 1 active runner/);
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.getByRole("button", { name: "Dismissing…" })).toBeDisabled(); expect(screen.getByText(/Design drift open · 1 active runner/).closest("[data-record='always-on']")).toHaveAttribute("data-state", "busy");
    expect(screen.getByRole("button", { name: "Open Always-On detail" })).toBeEnabled(); expect(screen.getByRole("button", { name: "Resume" })).toBeEnabled();
    await act(async () => { releaseDismiss(); });
    expect(await screen.findByText(/0 open observations · 1 active runner/)).toBeVisible();
  });
  it("keeps the last good summary after a failed write and clears the alert on Retry", async () => {
    const user = userEvent.setup();
    let gets = 0;
    mockApi({
      "GET /api/crew/projects/p1/always-on": () => { gets += 1; return alwaysOn(); },
      "POST /api/crew/projects/p1/always-on/observations/obs-1/dismiss": () => Promise.reject(new Error("write failed")),
    });
    render(<ActivityRecords projectId="p1" />);
    await screen.findByText(/1 open observation · 1 active runner/);
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(await screen.findByText(/Could not dismiss observation\./)).toBeVisible(); expect(screen.getByText(/1 open observation · 1 active runner/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(screen.queryByRole("alert")).toBeNull(); expect(screen.getByText(/1 open observation · 1 active runner/)).toBeVisible();
    expect(gets).toBeGreaterThanOrEqual(2);
  });
  it("refreshes Continuity in place after Resume", async () => {
    const user = userEvent.setup();
    let resumed = false;
    mockApi({
      "GET /api/crew/projects/p1/continuity": () => continuity({ checkpoints: [checkpoint(resumed ? "resumed" : "paused_for_owner")] }),
      "POST /api/crew/projects/p1/continuity/checkpoints/ckpt-restart/resume": () => {
        resumed = true;
        return checkpoint("resumed");
      },
    });
    render(<ActivityRecords projectId="p1" />);
    await screen.findByText(/Builder paused after a provider disconnect/);
    await user.click(screen.getByRole("button", { name: "Resume" }));
    expect(await screen.findByText(/No paused checkpoints/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
  });
  it("distinguishes proposed queued comparisons from running comparisons in the Compare evidence receipt", async () => {
    mockApi({
      "GET /api/crew/projects/p1/reality": () => reality({
        runs: [{ status: "proposed", baseRevision: "a41c9e2", fixtureDigest: "fixture-e421c7", candidates: [{}, {}] } as never],
      }),
    });
    const view = render(<ActivityRecords projectId="p1" />);
    const queuedRow = (await screen.findByText(/Comparison queued · Waiting for measurements/)).closest("[data-record='compare']") as HTMLElement;
    expect(queuedRow).toHaveAttribute("data-state", "queued");
    expect(queuedRow).not.toHaveTextContent("Comparison running");
    view.unmount();

    mockApi({
      "GET /api/crew/projects/p1/reality": () => reality({
        runs: [{ status: "running", baseRevision: "a41c9e2", fixtureDigest: "fixture-e421c7", candidates: [{}, {}] } as never],
      }),
    });
    render(<ActivityRecords projectId="p1" />);
    const runningRow = (await screen.findByText(/Comparison running · 2 candidates/)).closest("[data-record='compare']") as HTMLElement;
    expect(runningRow).toHaveAttribute("data-state", "running");
  });
});

const makeDecision = (id: string, title: string, ruleSummary: string, extra: Partial<CrewDecisionProject["decisions"][number]> = {}) => ({
  id, projectId: "p1", domain: "preferences", title, currentVersionId: `${id}-v1`,
  currentVersion: {
    id: `${id}-v1`, decisionId: id, versionNum: 1n, ruleSummary, choiceKind: "custom", rationale: "Keep rule intact.",
    assumptions: [], invalidationConditions: [], lifecycleState: "applicable" as const, sourceKind: "person_direct" as const,
    originRevision: "a41c9e2", approvedBy: "person", createdAt: "2026-11-07T15:00:00Z", scopes: [], evidence: [],
  },
  versions: [], createdAt: "2026-11-07T15:00:00Z", updatedAt: "2026-11-07T15:00:00Z", ...extra,
});
const makeFeature = (id: string, title: string, boundDecisionIds: string[], extra: Record<string, unknown> = {}) => ({
  id, projectId: "p1", featureKey: id, title, healthState: "verified", watcherEnabled: true,
  boundDecisionIds, boundCheckIds: [], boundPaths: [], boundDesignFrames: [], repairAttemptsForRev: 0,
  createdAt: "2026-11-07T15:00:00Z", updatedAt: "2026-11-07T15:00:00Z", ...extra,
});
const decisionProject = (): CrewDecisionProject => ({
  projectId: "p1",
  decisions: [
    makeDecision("dec-theme", "Theme rule", "Persist workspace theme preference across restarts.", { settingKey: "theme" }),
    makeDecision("dec-other", "Unrelated export rule", "Should not appear for theme-bound features.", { domain: "export" }),
  ],
});

describe("Feature health bound decision viewer", () => {
  it("opens each bound decision in active and paused states, returns focus to the originating feature, and omits the action on unbound rows", async () => {
    const user = userEvent.setup();
    const onBack = vi.fn();
    mockApi({
      "GET /api/crew/projects/p1/maintenance": () => ({
        projectId: "p1",
        features: [
          makeFeature("feat-prefs", "Preferences survive restart", ["dec-theme"], { boundCheckIds: ["chk-pref"] }),
          makeFeature("feat-format", "New format not checked", [], { healthState: "at_risk" }),
          makeFeature("feat-smoke", "Smoke test passed", ["dec-theme"], { healthState: "restored", watcherEnabled: false, boundCheckIds: ["chk-smoke"] }),
        ],
      }),
      "GET /api/crew/projects/p1/decisions": () => decisionProject(),
    });

    render(<RecordDestination projectId="p1" destination="feature-health" onBack={onBack} />);
    await screen.findByText("Preferences survive restart");

    const rows = screen.getAllByRole("listitem");
    expect(within(rows[0]!).getByRole("button", { name: "View bound decision: Preferences survive restart" })).toBeVisible();
    expect(within(rows[1]!).queryByRole("button", { name: /^View bound decision/ })).toBeNull();
    expect(within(rows[2]!).getByRole("button", { name: "View bound decision: Smoke test passed" })).toBeVisible();

    await user.click(within(rows[2]!).getByRole("button", { name: "View bound decision: Smoke test passed" }));
    const backToFeature = await screen.findByRole("button", { name: "Back to Feature health" });
    expect(backToFeature).toHaveFocus();
    expect(await screen.findByText("Theme rule")).toBeVisible();
    expect(screen.getByText("Persist workspace theme preference across restarts.")).toBeVisible();
    expect(screen.queryByText("Unrelated export rule")).toBeNull();

    await user.click(backToFeature);
    const restoredRows = screen.getAllByRole("listitem");
    expect(within(restoredRows[2]!).getByRole("button", { name: "View bound decision: Smoke test passed" })).toHaveFocus();
    expect(within(restoredRows[2]!).getByRole("button", { name: "Resume watcher: Smoke test passed" })).toBeVisible();
    expect(within(restoredRows[1]!).queryByRole("button", { name: /^View bound decision/ })).toBeNull();
    expect(onBack).not.toHaveBeenCalled();

    await user.click(within(restoredRows[0]!).getByRole("button", { name: "View bound decision: Preferences survive restart" }));
    expect(await screen.findByText("Theme rule")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Back to Feature health" }));
    expect(within(screen.getAllByRole("listitem")[0]!).getByRole("button", { name: "View bound decision: Preferences survive restart" })).toHaveFocus();
  });

  it("handles loading, error + Retry, partial missing IDs, deletedAt filtering, and duplicate IDs", async () => {
    const user = userEvent.setup();
    let attempts = 0;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    mockApi({
      "GET /api/crew/projects/p1/maintenance": () => ({
        projectId: "p1",
        features: [makeFeature("feat-mix", "Mixed feature", ["dec-theme", "dec-theme", "dec-del", "dec-gone"])],
      }),
      "GET /api/crew/projects/p1/decisions": async () => {
        attempts += 1;
        if (attempts === 1) { await gate; throw new Error("offline"); }
        return {
          projectId: "p1",
          decisions: [
            makeDecision("dec-theme", "Theme rule", "Persist theme."),
            makeDecision("dec-del", "Deleted rule", "Should be hidden.", { deletedAt: "2026-11-08T00:00:00Z" }),
          ],
        };
      },
    });

    render(<RecordDestination projectId="p1" destination="feature-health" onBack={vi.fn()} />);
    await user.click(await screen.findByRole("button", { name: "View bound decision: Mixed feature" }));
    expect(screen.getByRole("status")).toHaveTextContent("Loading…");
    expect(screen.getByRole("heading", { name: "Bound decisions" })).toBeVisible();
    await act(async () => { release(); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not refresh bound decisions.");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Theme rule")).toBeVisible();
    expect(screen.queryByText("Deleted rule")).toBeNull();
    expect(screen.getByText(/Unavailable bound decisions:/)).toHaveTextContent("dec-del, dec-gone");
  });

  it("supports supersede and delete writes, reloading into updated rule and missing-ID fallback", async () => {
    const user = userEvent.setup();
    let decisions = [makeDecision("dec-theme", "Theme rule", "Original summary.")];
    mockApi({
      "GET /api/crew/projects/p1/maintenance": () => ({
        projectId: "p1",
        features: [makeFeature("feat-prefs", "Preferences", ["dec-theme"])],
      }),
      "GET /api/crew/projects/p1/decisions": () => ({ projectId: "p1", decisions }),
      "POST /api/crew/projects/p1/decisions/dec-theme/supersede": (_m, _p, body) => {
        const next = makeDecision("dec-theme", "Theme rule", String((body as { ruleSummary: string }).ruleSummary));
        decisions = [next];
        return next;
      },
      "DELETE /api/crew/projects/p1/decisions/dec-theme": () => { decisions = []; return null; },
    });

    render(<RecordDestination projectId="p1" destination="feature-health" onBack={vi.fn()} />);
    await user.click(await screen.findByRole("button", { name: "View bound decision: Preferences" }));
    await screen.findByText("Original summary.");
    await user.click(screen.getByRole("button", { name: "Revise rule Theme rule" }));
    const input = screen.getByLabelText("Updated rule");
    await user.clear(input);
    await user.type(input, "Updated summary.");
    await user.click(screen.getByRole("button", { name: "Save revision for Theme rule" }));
    expect(await screen.findByText("Updated summary.")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Delete Theme rule" }));
    await user.click(screen.getByRole("button", { name: /^Delete.*permanently/ }));
    expect(await screen.findByText("No active decision record matches this feature.")).toBeVisible();
    expect(screen.getByText("dec-theme")).toBeVisible();
  });

  it("does not steal external focus on Back and resets cleanly on projectId change without stale header flash", async () => {
    const user = userEvent.setup();
    mockApi({
      "GET /api/crew/projects/p1/maintenance": () => ({ projectId: "p1", features: [makeFeature("feat-p1", "P1 feature", ["dec-theme"])] }),
      "GET /api/crew/projects/p1/decisions": () => decisionProject(),
      "GET /api/crew/projects/p2/maintenance": () => ({ projectId: "p2", features: [makeFeature("feat-p2", "P2 feature", [], { projectId: "p2" })] }),
    });

    const view = render(<>
      <button type="button">Outside</button>
      <RecordDestination projectId="p1" destination="feature-health" onBack={vi.fn()} />
    </>);
    await user.click(await screen.findByRole("button", { name: "View bound decision: P1 feature" }));
    await screen.findByText("Theme rule");
    const outside = screen.getByRole("button", { name: "Outside" });
    outside.focus();
    fireEvent.click(screen.getByRole("button", { name: "Back to Feature health" }));
    expect(outside).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "View bound decision: P1 feature" }));
    expect(await screen.findByRole("button", { name: "Back to Feature health" })).toHaveFocus();
    view.rerender(<>
      <button type="button">Outside</button>
      <RecordDestination projectId="p2" destination="feature-health" onBack={vi.fn()} />
    </>);
    expect(screen.queryByRole("heading", { name: /Bound decision/ })).toBeNull();
    expect(screen.getByRole("heading", { name: "Feature health" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Back to Activity" })).toHaveFocus();
    expect(await screen.findByText("P2 feature")).toBeVisible();
  });

  it.each(["mixed", "paused", "registration"] as const)(
    "UX-575: scrolls restored bound-decision button into view with focus-ring clearance and preserves Tab order in %s state",
    async (variant) => {
      const user = userEvent.setup();
      const origScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");
      const scrolled: Array<{ target: HTMLElement; arg: unknown }> = [];
      Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
        configurable: true,
        writable: true,
        value(this: HTMLElement, arg?: unknown) {
          scrolled.push({ target: this, arg });
        },
      });

      try {
        const paused = variant === "paused";
        mockApi({
          "GET /api/crew/projects/p1/maintenance": () => ({
            projectId: "p1",
            features: [
              makeFeature("feat-prefs", "Preferences survive restart", ["dec-theme"], { watcherEnabled: !paused, boundCheckIds: ["chk-pref"] }),
              makeFeature("feat-format", "New format not checked", [], { healthState: "at_risk", watcherEnabled: !paused }),
              makeFeature("feat-smoke", "Smoke test passed", ["dec-theme"], { healthState: "restored", watcherEnabled: !paused, boundCheckIds: ["chk-smoke"] }),
            ],
          }),
          "GET /api/crew/projects/p1/decisions": () => decisionProject(),
        });

        render(<RecordDestination projectId="p1" destination="feature-health" onBack={vi.fn()} />);
        await screen.findByText("Smoke test passed");

        if (variant === "registration") {
          await user.click(screen.getByText("Register feature"));
          expect(screen.getByLabelText("Feature key")).toBeVisible();
        }

        const rows = screen.getAllByRole("listitem");
        expect(within(rows[1]!).queryByRole("button", { name: /^View bound decision/ })).toBeNull();
        const smokeViewBtn = within(rows[2]!).getByRole("button", { name: "View bound decision: Smoke test passed" });
        await user.click(smokeViewBtn);

        const backToFeature = await screen.findByRole("button", { name: "Back to Feature health" });
        expect(backToFeature).toHaveFocus();
        expect(await screen.findByText("Theme rule")).toBeVisible();

        scrolled.length = 0;
        await user.click(backToFeature);

        const restoredRows = screen.getAllByRole("listitem");
        const restoredBtn = within(restoredRows[2]!).getByRole("button", { name: "View bound decision: Smoke test passed" });
        expect(restoredBtn).toHaveFocus();
        expect(scrolled).toContainEqual({ target: restoredBtn, arg: { block: "nearest" } });
        expect(within(restoredRows[1]!).queryByRole("button", { name: /^View bound decision/ })).toBeNull();

        await user.tab();
        expect(screen.getByText("Register feature")).toHaveFocus();
        if (paused) {
          expect(within(screen.getByRole("status", { name: "Watcher paused" })).getByRole("button", { name: "Resume watcher" })).toBeVisible();
        }
        await user.tab({ shift: true });
        expect(restoredBtn).toHaveFocus();
        await user.tab({ shift: true });
        expect(within(restoredRows[2]!).getByRole("button", {
          name: `${paused ? "Resume watcher" : "Pause watcher"}: Smoke test passed`,
        })).toHaveFocus();
      } finally {
        if (origScrollIntoView) {
          Object.defineProperty(HTMLElement.prototype, "scrollIntoView", origScrollIntoView);
        } else {
          Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
        }
      }
    },
  );

  it("UX-575: defines scroll-margin-block clearance exceeding the 4px focus ring without overriding form inputs", () => {
    const css = readFileSync(join(import.meta.dirname, "../nextgen.css"), "utf8");
    expect(css).toMatch(/\.cng-section\s*:where\(button,\s*input,\s*summary,\s*\[tabindex\]\)[\s\S]*?\.cng-records\s*:is\(button,\s*a\)[\s\S]*?\.cng-dest\s*:is\(button,\s*a\)\s*\{[^}]*scroll-margin-block:\s*16px;/);
    expect(css).toMatch(/\.cng-input,\s*\.cng-textarea\s*\{[^}]*scroll-margin-block:\s*72px;/);
    expect(css).toMatch(/\.cng-form\s+\.cng-btn\s*\{[^}]*scroll-margin-block:\s*72px;/);
  });
});
