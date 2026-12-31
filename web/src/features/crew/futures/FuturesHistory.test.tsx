import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import type { SupersedeDecisionRequest } from "../../../generated/SupersedeDecisionRequest";
import { ProjectDecisions } from "./Decisions";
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

const mkDecision = (
  id: string,
  title: string,
  domain: string,
  ruleSummary = `${title} summary`,
  choiceKind = "custom",
): CrewDecision => {
  const v = {
    id: `${id}-v1`,
    decisionId: id,
    versionNum: 1n,
    ruleSummary,
    choiceKind,
    rationale: "",
    assumptions: [],
    invalidationConditions: [],
    lifecycleState: "recorded" as const,
    sourceKind: "person_direct" as const,
    originRevision: "abcdef123456",
    approvedBy: "person",
    createdAt: "2026-01-01T00:00:00Z",
    scopes: [],
    evidence: [],
  };
  return {
    id,
    projectId: "p1",
    domain,
    settingKey: `workspace.${domain}`,
    title,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    currentVersionId: v.id,
    currentVersion: v,
    versions: [v],
  };
};

it("restores focus to the initiating Revise button across conflicting and non-conflicting rules on Cancel and Escape", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  const ruleThree = mkDecision("d3", "Rule Three", "auth", "Require verification", "custom");
  vi.spyOn(client, "request")
    .mockResolvedValueOnce({ enabled: true, experiments: [] })
    .mockResolvedValueOnce({ projectId: "p1", decisions: [ruleOne, ruleTwo, ruleThree] });

  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));

  const rules = await screen.findByRole("region", { name: "Project rules" });
  expect(within(rules).getByRole("status", { name: "Conflicting project rules" })).toBeVisible();

  // First conflicting Revise button (in conflict card) -> Cancel and Escape return focus to the first button.
  await user.click(within(rules).getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.click(within(rules).getByRole("button", { name: "Cancel revising Rule One" }));
  const afterFirstCancel = within(rules).getAllByRole("button", { name: "Revise rule Rule One" });
  expect(afterFirstCancel).toHaveLength(2);
  expect(afterFirstCancel[0]).toHaveFocus();
  expect(afterFirstCancel[1]).not.toHaveFocus();

  await user.click(afterFirstCancel[0]!);
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("dialog")).toBeVisible();
  const afterFirstEscape = within(rules).getAllByRole("button", { name: "Revise rule Rule One" });
  expect(afterFirstEscape[0]).toHaveFocus();
  expect(afterFirstEscape[1]).not.toHaveFocus();

  // Second conflicting Revise button (in ordinary rule row) -> Cancel and Escape return focus to the second button.
  await user.click(afterFirstEscape[1]!);
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.click(within(rules).getByRole("button", { name: "Cancel revising Rule One" }));
  const afterSecondCancel = within(rules).getAllByRole("button", { name: "Revise rule Rule One" });
  expect(afterSecondCancel[1]).toHaveFocus();
  expect(afterSecondCancel[0]).not.toHaveFocus();

  await user.click(afterSecondCancel[1]!);
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.keyboard("{Escape}");
  const afterSecondEscape = within(rules).getAllByRole("button", { name: "Revise rule Rule One" });
  expect(afterSecondEscape[1]).toHaveFocus();
  expect(afterSecondEscape[0]).not.toHaveFocus();

  // Non-conflicting rule -> Cancel and Escape return focus to its Revise button.
  await user.click(within(rules).getByRole("button", { name: "Revise rule Rule Three" }));
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.click(within(rules).getByRole("button", { name: "Cancel revising Rule Three" }));
  expect(within(rules).getByRole("button", { name: "Revise rule Rule Three" })).toHaveFocus();

  await user.click(within(rules).getByRole("button", { name: "Revise rule Rule Three" }));
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(within(rules).getByRole("button", { name: "Revise rule Rule Three" })).toHaveFocus();
});

it("falls back to the ordinary rule row Revise button when a conflict disappears while editing", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  const resolvedRuleTwo = mkDecision("d2", "Rule Two", "theme", "Keep personal choices", "preserve");
  const onSupersede = vi.fn().mockResolvedValue(true);
  const onDelete = vi.fn();

  const user = userEvent.setup();
  const { rerender } = render(
    <ProjectDecisions decisions={[ruleOne, ruleTwo]} busy={false} onSupersede={onSupersede} onDelete={onDelete} />,
  );

  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  expect(screen.getByLabelText("Updated rule")).toHaveFocus();

  rerender(
    <ProjectDecisions decisions={[ruleOne, resolvedRuleTwo]} busy={false} onSupersede={onSupersede} onDelete={onDelete} />,
  );
  expect(screen.queryByRole("status", { name: "Conflicting project rules" })).toBeNull();
  expect(screen.getByLabelText("Updated rule")).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Cancel revising Rule One" }));
  expect(screen.getByRole("button", { name: "Revise rule Rule One" })).toHaveFocus();

  // Also verify Escape fallback when the conflict disappears during a fresh edit.
  rerender(
    <ProjectDecisions decisions={[ruleOne, ruleTwo]} busy={false} onSupersede={onSupersede} onDelete={onDelete} />,
  );
  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  rerender(
    <ProjectDecisions decisions={[ruleOne, resolvedRuleTwo]} busy={false} onSupersede={onSupersede} onDelete={onDelete} />,
  );
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Revise rule Rule One" })).toHaveFocus();
});

it("never steals deliberate focus moves when a revision finishes saving", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  let resolveSave!: (saved: boolean) => void;
  const pendingSave = new Promise<boolean>((resolve) => {
    resolveSave = resolve;
  });
  const onSupersede = vi.fn().mockReturnValue(pendingSave);

  const user = userEvent.setup();
  render(
    <>
      <button type="button">Outside control</button>
      <ProjectDecisions decisions={[ruleOne, ruleTwo]} busy={false} onSupersede={onSupersede} onDelete={vi.fn()} />
    </>,
  );

  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  await user.click(screen.getByRole("button", { name: "Save revision for Rule One" }));
  const outside = screen.getByRole("button", { name: "Outside control" });
  await user.click(outside);
  expect(outside).toHaveFocus();

  await act(async () => {
    resolveSave(true);
    await pendingSave;
  });
  expect(outside).toHaveFocus();
});

it("restores focus across Enter and Space keyboard activation for conflict-card and row Revise buttons", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  const revisedRuleOne: CrewDecision = {
    ...ruleOne,
    currentVersionId: "d1-v2",
    currentVersion: { ...ruleOne.currentVersion!, id: "d1-v2", versionNum: 2n, ruleSummary: "Keep user choice" },
  };
  vi.spyOn(client, "request")
    .mockResolvedValueOnce({ enabled: true, experiments: [] })
    .mockResolvedValueOnce({ projectId: "p1", decisions: [ruleOne, ruleTwo] })
    .mockResolvedValueOnce(revisedRuleOne);

  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));

  const rules = await screen.findByRole("region", { name: "Project rules" });
  const conflictFirst = within(rules).getAllByRole("button", { name: "Revise rule Rule One" })[0]!;
  act(() => conflictFirst.focus());
  await user.keyboard("{Enter}");
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(within(rules).getAllByRole("button", { name: "Revise rule Rule One" })[0]).toHaveFocus();

  await user.keyboard(" ");
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.click(within(rules).getByRole("button", { name: "Cancel revising Rule One" }));
  expect(within(rules).getAllByRole("button", { name: "Revise rule Rule One" })[0]).toHaveFocus();

  const rowSecond = within(rules).getAllByRole("button", { name: "Revise rule Rule One" })[1]!;
  act(() => rowSecond.focus());
  await user.keyboard("{Enter}");
  expect(within(rules).getByLabelText("Updated rule")).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(within(rules).getAllByRole("button", { name: "Revise rule Rule One" })[1]).toHaveFocus();

  await user.keyboard(" ");
  const input = within(rules).getByLabelText("Updated rule");
  expect(input).toHaveFocus();
  await user.clear(input);
  await user.type(input, "Keep user choice");
  await user.click(within(rules).getByRole("button", { name: "Save revision for Rule One" }));
  const afterRowSave = within(rules).getAllByRole("button", { name: "Revise rule Rule One" });
  expect(afterRowSave[1]).toHaveFocus();
  expect(afterRowSave[0]).not.toHaveFocus();
});

it("restores focus to the initiating conflict-card button on Save when conflict persists and falls back to the row when resolved", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  let resolveNext!: () => void;
  let resolveConflict = false;

  function StatefulDecisions() {
    const [decisions, setDecisions] = useState([ruleOne, ruleTwo]);
    const [busy, setBusy] = useState(false);
    const handleSupersede = async (_id: string, body: SupersedeDecisionRequest) => {
      setBusy(true);
      await new Promise<void>((resolve) => { resolveNext = resolve; });
      setDecisions((current) =>
        current.map((d) =>
          d.id === "d1"
            ? {
                ...d,
                currentVersion: {
                  ...d.currentVersion!,
                  versionNum: d.currentVersion!.versionNum + 1n,
                  choiceKind: resolveConflict ? "policy" : "preserve",
                  ruleSummary: body.ruleSummary,
                },
              }
            : d,
        ),
      );
      setBusy(false);
      return true;
    };
    return <ProjectDecisions decisions={decisions} busy={busy} onSupersede={handleSupersede} onDelete={vi.fn()} />;
  }

  const user = userEvent.setup();
  render(<StatefulDecisions />);

  // Conflict persists after busy: false -> true -> false cycle -> focus returns to first (conflict-card) button.
  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  await user.click(screen.getByRole("button", { name: "Save revision for Rule One" }));
  expect(screen.getByRole("button", { name: "Save revision for Rule One" })).toBeDisabled();
  await act(async () => { resolveNext(); });
  const afterConflictSave = screen.getAllByRole("button", { name: "Revise rule Rule One" });
  expect(afterConflictSave[0]).toHaveFocus();
  expect(afterConflictSave[1]).not.toHaveFocus();

  // Conflict resolves on Save -> falls back to the ordinary rule row button.
  resolveConflict = true;
  await user.click(afterConflictSave[0]!);
  await user.click(screen.getByRole("button", { name: "Save revision for Rule One" }));
  await act(async () => { resolveNext(); });
  expect(screen.queryByRole("status", { name: "Conflicting project rules" })).toBeNull();
  expect(screen.getByRole("button", { name: "Revise rule Rule One" })).toHaveFocus();
});

it("falls back cleanly when the edited rule itself disappears from decisions", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  const onDelete = vi.fn();

  function Harness({ decisions, onSupersede }: { decisions: CrewDecision[]; onSupersede: (id: string, body: SupersedeDecisionRequest) => Promise<boolean> }) {
    const fallbackRef = useRef<HTMLButtonElement>(null);
    return (
      <>
        <button ref={fallbackRef} type="button">Project history</button>
        <ProjectDecisions decisions={decisions} busy={false} fallbackFocusRef={fallbackRef} onSupersede={onSupersede} onDelete={onDelete} />
      </>
    );
  }

  const user = userEvent.setup();
  const onSupersede = vi.fn().mockResolvedValue(true);
  const { rerender } = render(<Harness decisions={[ruleOne, ruleTwo]} onSupersede={onSupersede} />);

  // Edited rule disappears while editing -> falls back to remaining rule's Revise button.
  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  rerender(<Harness decisions={[ruleTwo]} onSupersede={onSupersede} />);
  expect(screen.getByRole("button", { name: "Revise rule Rule Two" })).toHaveFocus();

  // Last remaining rule disappears while editing -> falls back to fallbackFocusRef.
  await user.click(screen.getByRole("button", { name: "Revise rule Rule Two" }));
  rerender(<Harness decisions={[]} onSupersede={onSupersede} />);
  expect(screen.getByRole("button", { name: "Project history" })).toHaveFocus();
});

it("focuses the input without leaving a dangling focus target when re-activating Revise on the already-revising rule", async () => {
  const ruleOne = mkDecision("d1", "Rule One", "theme", "Keep personal choices", "preserve");
  const ruleTwo = mkDecision("d2", "Rule Two", "theme", "Follow organization default", "policy");
  const onSupersede = vi.fn().mockResolvedValue(true);

  const user = userEvent.setup();
  const { rerender } = render(
    <ProjectDecisions decisions={[ruleOne, ruleTwo]} busy={false} onSupersede={onSupersede} onDelete={vi.fn()} />,
  );

  // Open from the row button, then re-activate from the conflict-card button while Rule One is already revising.
  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[1]!);
  await user.click(screen.getAllByRole("button", { name: "Revise rule Rule One" })[0]!);
  expect(screen.getByLabelText("Updated rule")).toHaveFocus();

  // Move focus to the heading inside sectionRef and cycle busy; no dangling focus target may pull focus back to the input.
  const heading = screen.getByRole("heading", { name: "Project rules" });
  act(() => heading.focus());
  rerender(<ProjectDecisions decisions={[ruleOne, ruleTwo]} busy={true} onSupersede={onSupersede} onDelete={vi.fn()} />);
  rerender(<ProjectDecisions decisions={[ruleOne, ruleTwo]} busy={false} onSupersede={onSupersede} onDelete={vi.fn()} />);
  expect(heading).toHaveFocus();

  // Cancelling now returns focus to the conflict-card button (updated origin).
  await user.click(screen.getByRole("button", { name: "Cancel revising Rule One" }));
  const buttons = screen.getAllByRole("button", { name: "Revise rule Rule One" });
  expect(buttons[0]).toHaveFocus();
  expect(buttons[1]).not.toHaveFocus();
});
