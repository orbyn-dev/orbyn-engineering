import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { FuturesAction } from "./Futures";

afterEach(() => vi.restoreAllMocks());

it("jumps to decision history without running a preview or losing setup", async () => {
  const calls = vi.spyOn(client, "request").mockResolvedValueOnce({ enabled: true, experiments: [] }).mockResolvedValueOnce({ projectId: "p1", decisions: [] });
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));
  await user.click(await screen.findByRole("button", { name: "Decision history" }));
  expect(screen.getByRole("heading", { name: "Project history" })).toHaveFocus();
  expect(screen.getByLabelText("Example")).toHaveTextContent("Workspace theme");
  expect(calls).toHaveBeenCalledTimes(2);
});

it("restores focus across inline Delete/Keep and ProjectDecisions Revise/Delete flows", async () => {
  const mkRule = (id: string, title: string, domain: string): CrewDecision => {
    const v = { id: `${id}-v1`, decisionId: id, versionNum: 1n, ruleSummary: `${title} summary`, choiceKind: "custom", rationale: "", assumptions: [], invalidationConditions: [], lifecycleState: "recorded" as const, sourceKind: "person_direct" as const, originRevision: "abcdef123456", approvedBy: "person", createdAt: "2026-01-01T00:00:00Z", scopes: [], evidence: [] };
    return { id, projectId: "p1", domain, title, createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z", currentVersionId: v.id, currentVersion: v, versions: [v] };
  };
  const exp = { id: "e1", projectId: "p1", status: "proposed", revision: "abcdef123456", updatedAt: "2026-01-01T00:00:00Z", operation: { kind: "single", fixture: "theme" } };
  vi.spyOn(client, "request")
    .mockResolvedValueOnce({ enabled: true, experiments: [exp] })
    .mockResolvedValueOnce({ projectId: "p1", decisions: [mkRule("d1", "Rule One", "theme"), mkRule("d2", "Rule Two", "auth")] })
    .mockResolvedValueOnce(undefined)
    .mockResolvedValueOnce(exp);
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));
  const rules = await screen.findByRole("region", { name: "Project rules" });
  const reviseBtns = within(rules).getAllByRole("button", { name: /^Revise rule / });
  await user.click(reviseBtns[0]!);
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.click(within(rules).getByRole("button", { name: "Cancel revising Rule One" }));
  expect(within(rules).getAllByRole("button", { name: /^Revise rule / })[0]).toHaveFocus();
  await user.click(within(rules).getAllByRole("button", { name: /^Delete / })[0]!);
  expect(within(rules).getByRole("button", { name: "Keep Rule One" })).toHaveFocus();
  await user.click(within(rules).getByRole("button", { name: "Keep Rule One" }));
  expect(within(rules).getAllByRole("button", { name: /^Delete / })[0]).toHaveFocus();
  await user.click(within(rules).getAllByRole("button", { name: /^Delete / })[0]!);
  await user.click(within(rules).getByRole("button", { name: "Delete permanently: Rule One" }));
  expect(await within(rules).findByRole("button", { name: "Revise rule Rule Two" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: /Workspace theme/ }));
  await user.click(await screen.findByRole("button", { name: "Delete" }));
  expect(screen.getByRole("button", { name: "Keep" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Keep" }));
  expect(screen.getByRole("button", { name: "Delete" })).toHaveFocus();
});

it("offers Create new preview on a stale experiment and keeps Run replay for execution", async () => {
  const proposed: FuturesExperiment = {
    projectId: "p1", id: "ex1", status: "proposed", operation: { kind: "paradox", fixture: "theme" },
    revision: "a1b2c3", digest: "proof1", createdAt: "2026-12-13T01:00:00Z", updatedAt: "2026-12-13T01:00:00Z",
    dna: { available: true, profile: "limited", skills: [] },
  };
  const stale: FuturesExperiment = { ...proposed, status: "stale" };
  const calls = vi.spyOn(client, "request")
    .mockResolvedValueOnce({ enabled: true, experiments: [stale] })
    .mockResolvedValueOnce({ projectId: "p1", decisions: [] })
    .mockResolvedValueOnce(stale)
    .mockResolvedValueOnce(proposed);
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));
  await user.click(await screen.findByRole("button", { name: /Workspace theme.*Inputs changed/ }));
  expect(screen.getByText("The original inputs changed. Create a new preview to continue.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "New replay" })).toBeNull();
  const createPreview = screen.getByRole("button", { name: "Create new preview" });
  expect(createPreview).toBeVisible();
  await user.click(createPreview);
  expect(calls).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/futures/preview", { threadId: "t1", operation: stale.operation });
  expect(await screen.findByRole("button", { name: "Run replay" })).toBeVisible();
});

it("reserves requirement selection instructions for setup and labels the static combine preview list Selected requirements", async () => {
  const operation = { kind: "combine" as const, fixture: "notifications" as const, behaviors: ["offlineAccess" as const, "immediatePolicy" as const] };
  const proposed: FuturesExperiment = {
    projectId: "p1", id: "ex2", status: "proposed", operation,
    revision: "a1b2c3", digest: "proof2", createdAt: "2026-12-13T01:00:00Z", updatedAt: "2026-12-13T01:00:00Z",
    dna: { available: true, profile: "limited", skills: [] },
  };
  vi.spyOn(client, "request")
    .mockResolvedValueOnce({ enabled: true, experiments: [] })
    .mockResolvedValueOnce({ projectId: "p1", decisions: [] })
    .mockResolvedValueOnce(proposed);
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));
  await user.click(await screen.findByLabelText("Example"));
  await user.click(screen.getByRole("option", { name: "Notifications" }));
  await user.click(screen.getByLabelText("Experiment"));
  await user.click(screen.getByRole("option", { name: "Combine behaviors" }));
  expect(screen.getByText(/Select at least two requirements/)).toBeVisible();
  await user.click(screen.getByLabelText("Keep personal choices"));
  await user.click(screen.getByLabelText("Enforce policy immediately"));
  await user.click(screen.getByRole("button", { name: "Preview experiment" }));
  expect(await screen.findByText("Selected requirements")).toBeVisible();
  expect(screen.queryByText(/Select at least two requirements/)).toBeNull();
  const list = screen.getByRole("list", { name: "Selected requirements" });
  expect(within(list).getByText("Allow offline access")).toBeVisible();
  expect(within(list).getByText("Enforce policy immediately")).toBeVisible();
  expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
});
