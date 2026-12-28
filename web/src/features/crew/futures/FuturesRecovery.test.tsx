import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { CrewDecisionProject } from "../../../generated/CrewDecisionProject";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { useConnection } from "../../../product/state/connection";
import { FuturesAction } from "./Futures";

const base = "/api/crew/projects/p1/futures";
const decisionsBase = "/api/crew/projects/p1/decisions";
const empty = { enabled: true, experiments: [] };
const emptyDecisions: CrewDecisionProject = { projectId: "p1", decisions: [] };

const preview: FuturesExperiment = {
  projectId: "p1",
  id: "ex1",
  status: "proposed",
  operation: { kind: "paradox", fixture: "theme" },
  revision: "a1b2c3",
  digest: "proof1",
  createdAt: "2026-12-13T01:00:00Z",
  updatedAt: "2026-12-13T01:00:00Z",
  dna: { available: true, profile: "limited", skills: [] },
};

const rule: CrewDecision = {
  id: "dec-auth",
  projectId: "p1",
  domain: "theme",
  settingKey: "workspace.theme",
  title: "Workspace theme",
  currentVersionId: "v1-auth",
  currentVersion: {
    id: "v1-auth",
    decisionId: "dec-auth",
    versionNum: 1n,
    ruleSummary: "Keep personal choices",
    choiceKind: "preserve",
    rationale: "",
    assumptions: [],
    invalidationConditions: [],
    lifecycleState: "recorded",
    sourceKind: "futures_experiment",
    originRevision: "rev-1",
    approvedBy: "person",
    createdAt: "2026-12-13T01:00:00Z",
    scopes: [],
    evidence: [],
  },
  versions: [],
  createdAt: "2026-12-13T01:00:00Z",
  updatedAt: "2026-12-13T01:00:00Z",
};

const mount = async () => {
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));
  return user;
};

beforeEach(() => useConnection.setState({ remote: false, offline: false, serviceDown: false }));
afterEach(() => {
  vi.restoreAllMocks();
  act(() => useConnection.setState({ remote: false, offline: false, serviceDown: false }));
});

describe("Futures disconnect/reconnect and auth recovery guards", () => {
  it.each([
    ["serviceDown", { serviceDown: true }, { serviceDown: false }],
    ["offline", { offline: true }, { offline: false }],
  ] as const)("disarms delete confirmation on %s and refreshes when reconnecting", async (_label, downState, upState) => {
    const updatedExperiment: FuturesExperiment = { ...preview, status: "stale" };
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce({ ...empty, experiments: [preview] })
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(preview)
      .mockResolvedValueOnce({ ...empty, experiments: [updatedExperiment] })
      .mockResolvedValueOnce(emptyDecisions);

    const user = await mount();
    await user.click(await screen.findByRole("button", { name: /Workspace theme.*Ready to replay/ }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(screen.getByRole("button", { name: "Delete permanently" })).toBeVisible();

    act(() => useConnection.setState(downState));
    expect(screen.queryByRole("button", { name: "Delete permanently" })).toBeNull();
    expect(screen.getByRole("button", { name: "Delete" })).toBeDisabled();
    expect(calls).toHaveBeenCalledTimes(3);

    act(() => useConnection.setState(upState));
    expect(await screen.findByText("Inputs changed")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Delete permanently" })).toBeNull();
    expect(screen.getByRole("button", { name: "Delete" })).toBeEnabled();
    expect(calls).toHaveBeenCalledTimes(5);
    expect(calls).toHaveBeenNthCalledWith(4, "GET", base, undefined, undefined);
    expect(calls).toHaveBeenNthCalledWith(5, "GET", decisionsBase, undefined, undefined);
  });

  it.each([401, 403] as const)(
    "clears stale project and decisions on %i refresh failure until a later refresh succeeds",
    async (status) => {
      const calls = vi.spyOn(client, "request")
        .mockResolvedValueOnce({ ...empty, experiments: [preview] })
        .mockResolvedValueOnce({ projectId: "p1", decisions: [rule] })
        .mockRejectedValueOnce(new client.ApiFailure(`http_${status}`, "Access denied.", status))
        .mockResolvedValueOnce({ projectId: "p1", decisions: [rule] })
        .mockRejectedValueOnce(new Error("Temporary outage."))
        .mockResolvedValueOnce({ projectId: "p1", decisions: [rule] })
        .mockResolvedValueOnce(empty)
        .mockResolvedValueOnce(emptyDecisions);

      const user = await mount();
      expect(await screen.findByRole("button", { name: "Preview experiment" })).toBeVisible();
      expect(screen.getByRole("region", { name: "Project rules" })).toBeVisible();
      expect(screen.getByRole("button", { name: /^Revise rule / })).toBeVisible();

      await user.click(screen.getByRole("button", { name: "Refresh" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("Access denied.");
      expect(screen.queryByRole("button", { name: "Preview experiment" })).toBeNull();
      expect(screen.queryByRole("region", { name: "Project rules" })).toBeNull();
      expect(screen.queryByRole("button", { name: /^Revise rule / })).toBeNull();
      expect(screen.queryByRole("button", { name: /Workspace theme/ })).toBeNull();

      // A subsequent transient error does not resurrect previously cached project or decisions.
      await user.click(screen.getByRole("button", { name: "Refresh" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("Temporary outage.");
      expect(screen.queryByRole("button", { name: "Preview experiment" })).toBeNull();
      expect(screen.queryByRole("region", { name: "Project rules" })).toBeNull();

      // A subsequent successful refresh restores the view cleanly.
      await user.click(screen.getByRole("button", { name: "Refresh" }));
      expect(await screen.findByRole("button", { name: "Preview experiment" })).toBeVisible();
      expect(screen.queryByRole("alert")).toBeNull();
      expect(calls).toHaveBeenCalledTimes(8);
    },
  );

  it.each([401, 403] as const)(
    "clears stale project and decisions when listDecisions fails with %i and keeps decisions cleared on partial recovery",
    async (status) => {
      const calls = vi.spyOn(client, "request")
        .mockResolvedValueOnce({ ...empty, experiments: [preview] })
        .mockResolvedValueOnce({ projectId: "p1", decisions: [rule] })
        // Refresh 1: api.list() succeeds, api.listDecisions() returns 401/403
        .mockResolvedValueOnce({ ...empty, experiments: [preview] })
        .mockRejectedValueOnce(new client.ApiFailure(`http_${status}`, "Decisions forbidden.", status))
        // Refresh 2 (partial recovery): api.list() succeeds, api.listDecisions() fails transiently
        .mockResolvedValueOnce({ ...empty, experiments: [preview] })
        .mockRejectedValueOnce(new Error("Decisions temporarily unavailable."));

      const user = await mount();
      expect(await screen.findByRole("region", { name: "Project rules" })).toBeVisible();
      expect(screen.getByText("Keep personal choices")).toBeVisible();

      await user.click(screen.getByRole("button", { name: "Refresh" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("Decisions forbidden.");
      expect(screen.queryByRole("button", { name: "Preview experiment" })).toBeNull();
      expect(screen.queryByRole("region", { name: "Project rules" })).toBeNull();
      expect(screen.queryByText("Keep personal choices")).toBeNull();

      // Partial recovery: project mounts again, decisions error is shown, stale rule is NOT resurrected.
      await user.click(screen.getByRole("button", { name: "Refresh" }));
      expect(await screen.findByRole("button", { name: "Preview experiment" })).toBeVisible();
      expect(await screen.findByText("Decisions temporarily unavailable.")).toBeVisible();
      expect(screen.queryByText("Keep personal choices")).toBeNull();
      expect(screen.queryByRole("button", { name: /^Revise rule / })).toBeNull();
      expect(calls).toHaveBeenCalledTimes(6);
    },
  );

  it("disarms ProjectDecisions delete confirmation on disconnect", async () => {
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce({ projectId: "p1", decisions: [rule] })
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce({ projectId: "p1", decisions: [rule] });

    const user = await mount();
    const rulesSection = await screen.findByRole("region", { name: "Project rules" });
    await user.click(rulesSection.querySelector("button:has(svg.lucide-trash-2)") as HTMLButtonElement);
    expect(screen.getByText("Delete this project rule permanently?")).toBeVisible();

    act(() => useConnection.setState({ serviceDown: true }));
    expect(screen.queryByText("Delete this project rule permanently?")).toBeNull();

    act(() => useConnection.setState({ serviceDown: false }));
    expect(await screen.findByRole("button", { name: "Preview experiment" })).toBeEnabled();
    expect(screen.queryByText("Delete this project rule permanently?")).toBeNull();
    expect(calls).toHaveBeenCalledTimes(4);
  });

  it("defers reconnect refresh while an action is in flight and runs it once the action settles", async () => {
    let finishInspect!: (row: FuturesExperiment) => void;
    const pendingInspect = new Promise<FuturesExperiment>((resolve) => { finishInspect = resolve; });
    const updatedExperiment: FuturesExperiment = { ...preview, status: "stale" };

    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce({ ...empty, experiments: [preview] })
      .mockResolvedValueOnce(emptyDecisions)
      .mockReturnValueOnce(pendingInspect)
      .mockResolvedValueOnce({ ...empty, experiments: [updatedExperiment] })
      .mockResolvedValueOnce(emptyDecisions);

    const user = await mount();
    await user.click(await screen.findByRole("button", { name: /Workspace theme.*Ready to replay/ }));
    expect(calls).toHaveBeenCalledTimes(3);

    act(() => useConnection.setState({ serviceDown: true }));
    act(() => useConnection.setState({ serviceDown: false }));
    // Still blocked by the in-flight inspect; reconnect refresh is deferred.
    expect(calls).toHaveBeenCalledTimes(3);

    await act(async () => { finishInspect(preview); await pendingInspect; });
    expect(await screen.findByText("Inputs changed")).toBeVisible();
    expect(calls).toHaveBeenCalledTimes(5);
  });
});
