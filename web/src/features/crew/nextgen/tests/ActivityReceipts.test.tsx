import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import type { AlwaysOnState } from "../../../../generated/AlwaysOnState";
import type { CrewContinuityState } from "../../../../generated/CrewContinuityState";
import type { CrewMaintenanceState } from "../../../../generated/CrewMaintenanceState";
import type { CrewRealityProject } from "../../../../generated/CrewRealityProject";
import type { CrewReturnBriefing } from "../../../../generated/CrewReturnBriefing";
import type { CrewWorkerCheckpoint } from "../../../../generated/CrewWorkerCheckpoint";
import type { CrewWorkspacesState } from "../../../../generated/CrewWorkspacesState";
import { ActivityRecords } from "../ActivityRecords";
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
});
