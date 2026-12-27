import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewDecision } from "../../../generated/CrewDecision";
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
