import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { CrewDecisionProject } from "../../../generated/CrewDecisionProject";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { useConnection } from "../../../product/state/connection";
import { FuturesAction } from "./Futures";
import { Guidance, Report } from "./Report";
import { experimentBrief } from "./CopyBrief";
import { futuresApi } from "./api";

const base = "/api/crew/projects/p1/futures";
const decisionsBase = "/api/crew/projects/p1/decisions";
const emptyDecisions: CrewDecisionProject = { projectId: "p1", decisions: [] };
const preview: FuturesExperiment = {
  projectId: "p1", id: "ex1", status: "proposed", operation: {kind: "paradox", fixture: "theme"},
  revision: "a1b2c3", digest: "proof1", createdAt: "2026-12-13T01:00:00Z", updatedAt: "2026-12-13T01:00:00Z",
  dna: {available: true, profile: "limited", skills: [
    {name: "how", state: "selected", delivery: "tool", read: "unobserved", check: "Trace saved state"},
    {name: "orbyn-ui-design", state: "explicitOnly", delivery: "unavailable", read: "unavailable", check: "Compare screens", reason: "Excluded by the active profile"},
  ]},
};
const history = {before: "dark", persisted: {resolved: "dark"}, actual: "dark", currentDefaultWins: "light"};
const pair = {
  first: {...history, actions: [], explicitWins: "light"},
  second: {...history, actions: ["chooseInitial"], explicitWins: "dark"},
};
const report = {outcome: "decision", reason: "The rows are identical.", fixture: {futureDefault: "light"}, pair, legacyAmbiguous: true};
const waiting: FuturesExperiment = {...preview, status: "awaitingDecision", report};
const empty = {enabled: true, experiments: []};
const mount = async () => {
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", {name: "Explore consequences"}));
  return user;
};
const pick = async (user: ReturnType<typeof userEvent.setup>, el: HTMLElement, name: string) => { await user.click(el); await user.click(screen.getByRole("option", { name })); };
beforeEach(() => useConnection.setState({remote: false}));
afterEach(() => { vi.restoreAllMocks(); act(() => useConnection.setState({remote: false})); });

describe("Futures in a Team thread", () => {
  it("opens directly in setup and waits for a person to preview and replay", async () => {
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(preview)
      .mockResolvedValueOnce(waiting)
      .mockResolvedValueOnce({...waiting, status: "recorded", decision: {choice: "preserve", digest: "proof1", save_kind: "project_rule"},
        report: {...report, decisionReplay: {reason: "Matched the agreed rule.", pair}}})
      .mockResolvedValueOnce(emptyDecisions);
    const user = await mount();
    const submit = await screen.findByRole("button", {name: "Preview experiment"});
    expect(screen.getByLabelText("Example")).toHaveTextContent("Workspace theme");
    expect(screen.getByText("Replays and decisions stay on this device.")).toBeVisible();
    expect(screen.queryByRole("button", {name: /enable|disable/i})).toBeNull();
    expect(calls).toHaveBeenCalledTimes(2);
    expect(calls).toHaveBeenCalledWith("GET", base, undefined, expect.any(AbortSignal));
    expect(calls).toHaveBeenCalledWith("GET", decisionsBase, undefined, expect.any(AbortSignal));
    await user.click(submit);
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation: preview.operation});
    expect(calls).toHaveBeenCalledTimes(3);
    await user.click(screen.getByText("Skills · 1 selected"));
    expect(screen.getByText("Excluded by the active profile")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Run replay"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/start`, {digest: "proof1"});
    const table = await screen.findByRole("table", {name: "Two histories"});
    expect(within(table).getByText("Keep choices")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Reset default"}));
    expect(within(table).getByText("Saved value")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Change default to Light"}));
    await pick(user, screen.getByLabelText("Your decision"), "Keep personal choices");
    await user.click(screen.getByRole("button", {name: "Save and replay"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/decide`, {digest: "proof1", choice: "preserve", save_kind: "project_rule"});
    expect(await screen.findByText("Matched the agreed rule.")).toBeVisible();
    expect(screen.getByText("Project rule")).toBeVisible();
    expect(screen.queryByLabelText("Your decision")).toBeNull();
    expect(screen.getByText(/Older records still/)).toBeVisible();
  });

  it("reopens a deferred question and preserves a custom rule on a stale write", async () => {
    const deferred = {...waiting, status: "deferred", decision: {choice: "defer", digest: "proof1"}};
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce({...empty, experiments: [deferred]})
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(deferred)
      .mockRejectedValueOnce(new Error("Review the new revision."))
      .mockResolvedValueOnce({...empty, experiments: [{...waiting, status: "stale"}]})
      .mockResolvedValueOnce(emptyDecisions);
    const user = await mount();
    await user.click(await screen.findByRole("button", {name: /Workspace theme.*Deferred/}));
    await pick(user, screen.getByLabelText("Your decision"), "Describe another rule");
    expect(screen.getByRole("button", {name: "Save decision"})).toBeDisabled();
    await user.type(screen.getByLabelText("Your rule"), "Ask on next launch");
    await user.click(screen.getByRole("button", {name: "Save decision"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/decide`, {
      digest: "proof1", choice: "custom", rule: "Ask on next launch", save_kind: "project_rule",
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Review the new revision.");
    expect(screen.getByLabelText("Your rule")).toHaveValue("Ask on next launch");
    await user.click(screen.getByRole("button", {name: "Refresh"}));
    expect(await screen.findByText("Inputs changed")).toBeVisible();
    expect(screen.queryByLabelText("Your decision")).toBeNull();
  });

  it("keeps cancellation authoritative if an older start response arrives later", async () => {
    let finish!: (row: FuturesExperiment) => void;
    const pending = new Promise<FuturesExperiment>((resolve) => { finish = resolve; });
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(preview)
      .mockReturnValueOnce(pending)
      .mockResolvedValueOnce({...preview, status: "cancelled"});
    const user = await mount();
    await user.click(await screen.findByRole("button", {name: "Preview experiment"}));
    await user.click(screen.getByRole("button", {name: "Run replay"}));
    await user.click(screen.getByRole("button", {name: "Stop replay"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/cancel`);
    await act(async () => { finish(waiting); await pending; });
    expect(screen.getByText("Cancelled")).toBeVisible();
    expect(screen.queryByText("Decision needed")).toBeNull();
  });

  it("requests only selected behaviors and asks for confirmation before deletion", async () => {
    const operation = {kind: "combine", fixture: "notifications", behaviors: ["offlineAccess", "immediatePolicy"]};
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce({...preview, operation})
      .mockResolvedValueOnce(null);
    const user = await mount();
    await pick(user, await screen.findByLabelText("Example"), "Notifications");
    await pick(user, screen.getByLabelText("Experiment"), "Combine behaviors");
    await user.click(screen.getByLabelText("Keep personal choices"));
    expect(screen.getByRole("button", {name: "Preview experiment"})).toBeDisabled();
    await user.click(screen.getByLabelText("Enforce policy immediately"));
    await user.click(screen.getByRole("button", {name: "Preview experiment"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation});
    await user.click(screen.getByRole("button", {name: "Delete"}));
    expect(calls).toHaveBeenCalledTimes(3);
    await user.click(screen.getByRole("button", {name: "Delete permanently"}));
    expect(calls).toHaveBeenCalledWith("DELETE", `${base}/ex1`);
    expect(await screen.findByText("No saved experiments yet.")).toBeVisible();
    expect(screen.getByRole("button", {name: "Preview experiment"})).toBeEnabled();
    expect(calls).toHaveBeenCalledTimes(4);
  });

  it("withholds setup when the service refuses access and lets a person retry", async () => {
    const calls = vi.spyOn(client, "request")
      .mockRejectedValueOnce(new Error("Trust this project first."))
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce(emptyDecisions);
    const user = await mount();
    expect(await screen.findByRole("alert")).toHaveTextContent("Trust this project first.");
    expect(screen.queryByLabelText("Example")).toBeNull();
    await user.click(screen.getByRole("button", {name: "Refresh"}));
    expect(await screen.findByLabelText("Example")).toHaveTextContent("Workspace theme");
    expect(calls.mock.calls.map(([method]) => method)).toEqual(["GET", "GET", "GET", "GET"]);
  });

  it("does not expose local experiments on remote connections or accept unsafe path segments", () => {
    useConnection.setState({remote: true});
    render(<FuturesAction projectId="p1" threadId="t1" />);
    expect(screen.queryByRole("button", {name: "Explore consequences"})).toBeNull();
    expect(() => futuresApi("..")).toThrow("Invalid Futures identifier.");
    expect(() => futuresApi("p1").inspect("other/project")).toThrow("Invalid Futures identifier.");
    expect(() => futuresApi("p1").deleteDecision("../bad")).toThrow("Invalid Futures identifier.");
  });

  it("binds the model to the preview and copies a reproducible brief without posting it", async () => {
    const model = {
      label: "Team colors", storage: "resolvedAndOverride", behavior: "useOverride",
      settledPolicy: "explicitWins", hasLegacyRows: false,
    };
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce({...preview, model})
      .mockResolvedValueOnce({...preview, model, status: "completed", report: {
        ...report, legacyAmbiguous: false, outcome: "settled", reason: "All 13 histories met the agreed rule.",
      }});
    const user = await mount();
    const copy = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    await user.click(await screen.findByText("Model a project setting"));
    const name = await screen.findByLabelText("Setting name");
    expect(screen.getByRole("button", {name: "Preview experiment"})).toBeDisabled();
    await user.type(name, "Team colors");
    await pick(user, screen.getByLabelText("Saved state"), "Value and personal override");
    await pick(user, screen.getByLabelText("After restart"), "Read the personal override");
    await pick(user, screen.getByLabelText("Agreed rule"), "Keep personal choices");
    await user.click(screen.getByLabelText(/Older records contain/));
    await user.click(screen.getByRole("button", {name: "Preview experiment"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation: preview.operation, model});
    expect(await screen.findByText("Assumptions for Team colors")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Run replay"}));
    expect(await screen.findByText("The model meets the agreed rule")).toBeVisible();
    expect(screen.queryByLabelText("Your decision")).toBeNull();
    await user.click(screen.getByRole("button", {name: "Copy Crew brief"}));
    const brief = copy.mock.calls[0]?.[0];
    expect(brief).toContain("Team colors");
    expect(brief).toContain("resolvedAndOverride");
    expect(brief).toContain("All 13 histories met the agreed rule.");
    expect(brief).toContain("proof1");
    expect(brief).not.toContain("threadId");
    expect(calls).toHaveBeenCalledTimes(4);
  });

  it("reports inaccessible model inputs without presenting a decision or claiming a pass", async () => {
    const record = {...preview, status: "inconclusive", report: {
      outcome: "inconclusive", reason: "A persistent source is inaccessible after restart.", historiesExamined: 0,
    }};
    vi.spyOn(client, "request")
      .mockResolvedValueOnce({...empty, experiments: [record]})
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(record);
    const user = await mount();
    await user.click(await screen.findByRole("button", {name: /Workspace theme.*Inconclusive/}));
    expect(await screen.findByText("Evidence is incomplete")).toBeVisible();
    expect(screen.getByText("0 histories examined")).toBeVisible();
    expect(screen.queryByLabelText("Your decision")).toBeNull();
    expect(screen.queryByRole("table", {name: "Two histories"})).toBeNull();
  });

  it("returns to the original combination with keyboard focus on the first requirement", async () => {
    const operation = {kind: "combine", fixture: "permissions", behaviors: ["offlineAccess", "immediatePolicy"]};
    const conflict = {...waiting, operation, report: {outcome: "decision", reason: "Offline conflict."}};
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce({...empty, experiments: [conflict]})
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(conflict)
      .mockResolvedValueOnce({...preview, operation});
    const user = await mount();
    await user.click(await screen.findByRole("button", {name: /Permissions.*Decision needed/}));
    await user.click(await screen.findByRole("button", {name: "Revise requirements"}));
    expect(screen.getByLabelText("Example")).toHaveTextContent("Permissions");
    expect(screen.getByLabelText("Experiment")).toHaveTextContent("Combine behaviors");
    expect(screen.getByLabelText("Keep personal choices")).toHaveFocus();
    expect(screen.getByLabelText("Keep personal choices")).not.toBeChecked();
    expect(screen.getByLabelText("Follow the organization default")).not.toBeChecked();
    expect(screen.getByLabelText("Allow offline access")).toBeChecked();
    expect(screen.getByLabelText("Enforce policy immediately")).toBeChecked();
    await user.click(screen.getByRole("button", {name: "Preview experiment"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation});
  });

  it("records an Example choice separately from a binding Project rule", async () => {
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce({...empty, experiments: [waiting]})
      .mockResolvedValueOnce(emptyDecisions)
      .mockResolvedValueOnce(waiting)
      .mockResolvedValueOnce({
        ...waiting,
        status: "recorded",
        decision: { choice: "preserve", digest: "proof1", save_kind: "example" },
      });
    const user = await mount();
    await user.click(await screen.findByRole("button", { name: /Workspace theme.*Decision needed/ }));
    await pick(user, screen.getByLabelText("Your decision"), "Keep personal choices");
    await user.click(screen.getByRole("radio", { name: /Example/ }));
    await user.click(screen.getByRole("button", { name: "Save and replay" }));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/decide`, {
      digest: "proof1", choice: "preserve", save_kind: "example",
    });
    expect(await screen.findByText("Example")).toBeVisible();
    expect(screen.getByText("Stays informational only. Does not bind later Team work.")).toBeVisible();
  });

  it("renders active rules, supersession, side-by-side conflicts, stale evidence, revision and permanent deletion", async () => {
    const ruleA: CrewDecision = {
      id: "dec-1",
      projectId: "p1",
      domain: "theme",
      settingKey: "workspace.theme",
      title: "Workspace theme",
      currentVersionId: "v2",
      currentVersion: {
        id: "v2",
        decisionId: "dec-1",
        versionNum: 2n,
        predecessorVersionId: "v1",
        ruleSummary: "Keep personal choices",
        choiceKind: "preserve",
        rationale: "Preserve explicit choices",
        assumptions: [],
        invalidationConditions: [],
        lifecycleState: "recorded",
        sourceKind: "futures_experiment",
        sourceRefId: "ex1",
        originRevision: "rev-new-123456",
        approvedBy: "person",
        createdAt: "2026-12-13T02:00:00Z",
        scopes: [],
        evidence: [{
          id: "ev-1",
          decisionVersionId: "v2",
          checkId: "restart-check",
          checkKind: "futures_replay",
          testedRevision: "rev-old-000000",
          configDigest: "cfg1",
          result: "pass",
          recordedAt: "2026-12-13T01:00:00Z",
        }],
      },
      versions: [
        {
          id: "v1",
          decisionId: "dec-1",
          versionNum: 1n,
          ruleSummary: "Follow default",
          choiceKind: "policy",
          rationale: "",
          assumptions: [],
          invalidationConditions: [],
          lifecycleState: "superseded",
          sourceKind: "futures_experiment",
          originRevision: "rev-old-000000",
          approvedBy: "person",
          createdAt: "2026-12-13T01:00:00Z",
          scopes: [],
          evidence: [],
        },
        {
          id: "v2",
          decisionId: "dec-1",
          versionNum: 2n,
          predecessorVersionId: "v1",
          ruleSummary: "Keep personal choices",
          choiceKind: "preserve",
          rationale: "Preserve explicit choices",
          assumptions: [],
          invalidationConditions: [],
          lifecycleState: "recorded",
          sourceKind: "futures_experiment",
          sourceRefId: "ex1",
          originRevision: "rev-new-123456",
          approvedBy: "person",
          createdAt: "2026-12-13T02:00:00Z",
          scopes: [],
          evidence: [{
            id: "ev-1",
            decisionVersionId: "v2",
            checkId: "restart-check",
            checkKind: "futures_replay",
            testedRevision: "rev-old-000000",
            configDigest: "cfg1",
            result: "pass",
            recordedAt: "2026-12-13T01:00:00Z",
          }],
        },
      ],
      createdAt: "2026-12-13T01:00:00Z",
      updatedAt: "2026-12-13T02:00:00Z",
    };
    const ruleB: CrewDecision = {
      id: "dec-2",
      projectId: "p1",
      domain: "theme",
      settingKey: "workspace.theme",
      title: "Organization default",
      currentVersionId: "v1b",
      currentVersion: {
        id: "v1b",
        decisionId: "dec-2",
        versionNum: 1n,
        ruleSummary: "Follow the organization default",
        choiceKind: "policy",
        rationale: "",
        assumptions: [],
        invalidationConditions: [],
        lifecycleState: "recorded",
        sourceKind: "person_direct",
        originRevision: "rev-new-123456",
        approvedBy: "person",
        createdAt: "2026-12-13T02:05:00Z",
        scopes: [],
        evidence: [{
          id: "ev-2",
          decisionVersionId: "v1b",
          checkId: "policy-check",
          checkKind: "futures_replay",
          testedRevision: "rev-new-123456",
          configDigest: "cfg2",
          result: "pass",
          recordedAt: "2026-12-13T02:05:00Z",
        }],
      },
      versions: [],
      createdAt: "2026-12-13T02:05:00Z",
      updatedAt: "2026-12-13T02:05:00Z",
    };
    const revisedRuleA: CrewDecision = {
      ...ruleA,
      currentVersionId: "v3",
      currentVersion: {
        ...ruleA.currentVersion!,
        id: "v3",
        versionNum: 3n,
        predecessorVersionId: "v2",
        ruleSummary: "Preserve explicit choices with migration",
      },
      versions: [
        ...ruleA.versions,
        {
          ...ruleA.currentVersion!,
          id: "v3",
          versionNum: 3n,
          predecessorVersionId: "v2",
          ruleSummary: "Preserve explicit choices with migration",
        },
      ],
    };

    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce({ projectId: "p1", decisions: [ruleA, ruleB] })
      .mockResolvedValueOnce(revisedRuleA)
      .mockResolvedValueOnce(null);

    const user = await mount();
    const conflict = await screen.findByRole("status", { name: "Conflicting project rules" });
    expect(within(conflict).getByText("2 active rules")).toBeVisible();
    expect(within(conflict).getByText("Keep personal choices")).toBeVisible();
    expect(within(conflict).getByText("Follow the organization default")).toBeVisible();
    expect(screen.getAllByText("v2 · Supersedes v1").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Evidence: Unknown").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Evidence: Verified").length).toBeGreaterThan(0);
    expect(screen.getByText("The restart check passed on the previous revision. The new format has not been checked.")).toBeVisible();

    const rulesSection = screen.getByRole("region", { name: "Project rules" });
    const reviseButtons = within(rulesSection).getAllByRole("button", { name: /^Revise rule / });
    await user.click(reviseButtons[0]!);
    const input = screen.getByLabelText("Updated rule");
    await user.clear(input);
    await user.type(input, "Preserve explicit choices with migration");
    await user.click(screen.getByRole("button", { name: /^Save revision for / }));
    expect(calls).toHaveBeenCalledWith("POST", `${decisionsBase}/dec-1/supersede`, expect.objectContaining({
      ruleSummary: "Preserve explicit choices with migration",
      choiceKind: "preserve",
    }));
    expect(await screen.findAllByText("v3 · Supersedes v2")).not.toHaveLength(0);

    const deleteButtons = within(rulesSection).getAllByRole("button", { name: /^Delete / });
    await user.click(deleteButtons[0]!);
    expect(screen.getByText("Delete this project rule permanently?")).toBeVisible();
    await user.click(screen.getByRole("button", { name: /^Delete permanently: / }));
    expect(calls).toHaveBeenCalledWith("DELETE", `${decisionsBase}/dec-1`);
    expect(screen.queryByRole("status", { name: "Conflicting project rules" })).toBeNull();
  });

  it("uses newest-first evidence ordering so revalidated rules show Verified and newer unknown results do not falsely show Verified", async () => {
    const revalidated: CrewDecision = {
      id: "dec-revalidated",
      projectId: "p1",
      domain: "theme",
      settingKey: "workspace.theme",
      title: "Revalidated rule",
      currentVersionId: "v1-reval",
      currentVersion: {
        id: "v1-reval",
        decisionId: "dec-revalidated",
        versionNum: 1n,
        ruleSummary: "Keep personal choices",
        choiceKind: "preserve",
        rationale: "",
        assumptions: [],
        invalidationConditions: [],
        lifecycleState: "recorded",
        sourceKind: "futures_experiment",
        originRevision: "rev-head-111",
        approvedBy: "person",
        createdAt: "2026-12-13T01:00:00Z",
        scopes: [],
        evidence: [
          {
            id: "ev-pass-new",
            decisionVersionId: "v1-reval",
            checkId: "restart-check",
            checkKind: "futures_replay",
            testedRevision: "rev-head-111",
            configDigest: "cfg-new",
            result: "pass",
            recordedAt: "2026-12-13T03:00:00Z",
          },
          {
            id: "ev-fail-old",
            decisionVersionId: "v1-reval",
            checkId: "restart-check",
            checkKind: "futures_replay",
            testedRevision: "rev-head-111",
            configDigest: "cfg-old",
            result: "fail",
            recordedAt: "2026-12-13T02:00:00Z",
          },
        ],
      },
      versions: [],
      createdAt: "2026-12-13T01:00:00Z",
      updatedAt: "2026-12-13T03:00:00Z",
    };
    const unknownLatest: CrewDecision = {
      id: "dec-unknown",
      projectId: "p1",
      domain: "notifications",
      settingKey: "workspace.notifications",
      title: "Unverified latest check",
      currentVersionId: "v1-unk",
      currentVersion: {
        id: "v1-unk",
        decisionId: "dec-unknown",
        versionNum: 1n,
        ruleSummary: "Allow offline notifications",
        choiceKind: "custom",
        rationale: "",
        assumptions: [],
        invalidationConditions: [],
        lifecycleState: "recorded",
        sourceKind: "futures_experiment",
        originRevision: "rev-head-222",
        approvedBy: "person",
        createdAt: "2026-12-13T01:00:00Z",
        scopes: [],
        evidence: [
          {
            id: "ev-unk-new",
            decisionVersionId: "v1-unk",
            checkId: "restart-check",
            checkKind: "futures_replay",
            testedRevision: "rev-head-222",
            configDigest: "cfg-new",
            result: "unknown",
            recordedAt: "2026-12-13T03:00:00Z",
          },
          {
            id: "ev-pass-old",
            decisionVersionId: "v1-unk",
            checkId: "restart-check",
            checkKind: "futures_replay",
            testedRevision: "rev-head-222",
            configDigest: "cfg-old",
            result: "pass",
            recordedAt: "2026-12-13T02:00:00Z",
          },
        ],
      },
      versions: [],
      createdAt: "2026-12-13T01:00:00Z",
      updatedAt: "2026-12-13T03:00:00Z",
    };

    vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce({ projectId: "p1", decisions: [revalidated, unknownLatest] });

    await mount();
    const rulesSection = await screen.findByRole("region", { name: "Project rules" });
    const revalCard = within(rulesSection).getByText("Revalidated rule").closest(".futures-decision-item") as HTMLElement;
    const unkCard = within(rulesSection).getByText("Unverified latest check").closest(".futures-decision-item") as HTMLElement;
    expect(within(revalCard).getByText("Evidence: Verified")).toBeVisible();
    expect(within(unkCard).getByText("Evidence: Unknown")).toBeVisible();
    expect(within(unkCard).queryByText("Evidence: Verified")).toBeNull();
  });

  it("preserves the revise-rule draft when superseding a project rule fails", async () => {
    const existingRule: CrewDecision = {
      id: "dec-keep-draft",
      projectId: "p1",
      domain: "theme",
      settingKey: "workspace.theme",
      title: "Workspace theme",
      currentVersionId: "v1-keep",
      currentVersion: {
        id: "v1-keep",
        decisionId: "dec-keep-draft",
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

    vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce({ projectId: "p1", decisions: [existingRule] })
      .mockRejectedValueOnce(new Error("Could not save revision."));

    const user = await mount();
    const rulesSection = await screen.findByRole("region", { name: "Project rules" });
    await user.click(within(rulesSection).getByRole("button", { name: /^Revise rule / }));
    const input = screen.getByLabelText("Updated rule");
    await user.clear(input);
    await user.type(input, "Keep explicit choices even after policy sync");
    await user.click(screen.getByRole("button", { name: /^Save revision for / }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save revision.");
    expect(screen.getByLabelText("Updated rule")).toHaveValue("Keep explicit choices even after policy sync");
  });

  it("renders observed skill read-proof badges for verified, unobserved and unavailable skills", async () => {
    const user = userEvent.setup();
    render(
      <Guidance record={{
        ...preview,
        dna: {
          available: true,
          profile: "default",
          skills: [
            { name: "how", state: "selected", read: "verified_mcp", satisfiedState: "verified", revision: "abcdef1234567890", check: "Trace saved state" },
            { name: "tdd", state: "selected", read: "verified_fs", satisfiedState: "verified", revision: "123456abcdef7890", check: "Replay expected outcome" },
            { name: "orbyn-plan", state: "selected", read: "unobserved", check: "Identify policy decision" },
            { name: "orbyn-ui-design", state: "explicitOnly", read: "unavailable", check: "Compare screens", reason: "Excluded by the active profile" },
          ],
        },
      }} />,
    );
    await user.click(screen.getByText("Skills · 3 selected · 2 verified read"));
    expect(screen.getAllByText("Verified read")).toHaveLength(2);
    expect(screen.getByText("Unobserved")).toBeVisible();
    expect(screen.getByText("No tool read observed")).toBeVisible();
    expect(screen.getByText("Unavailable")).toBeVisible();
    expect(screen.getAllByText("Check: Verified")).toHaveLength(2);
    expect(screen.getAllByText("Check: Unknown")).toHaveLength(2);
  });

  it("keeps the original finding distinct from a saved, dismissed or cancelled choice", () => {
    const custom: FuturesExperiment = {...waiting, status: "recorded",
      model: {label: "Team colors", storage: "resolvedOnly", behavior: "keepSaved", hasLegacyRows: true},
      decision: {choice: "custom", digest: waiting.digest, rule: "Ask on next launch"}};
    expect(experimentBrief(custom)).toContain("Team colors");
    expect(experimentBrief(custom)).toContain('Recorded rule: "Ask on next launch"');
    const {rerender} = render(<Report record={custom} />);
    for (const row of [custom, {...custom, decision: {choice: "dismiss", digest: waiting.digest}},
      {...waiting, status: "cancelled"}] satisfies FuturesExperiment[]) {
      rerender(<Report record={row} />);
      expect(screen.getByText("The original replay found a policy choice")).toBeVisible();
      expect(screen.queryByText(/decision is open/i)).toBeNull();
    }
  });

  it("reports restoration only when both trials give consistent evidence", () => {
    const trial = (worker: string, passed: boolean) => ({worker, restored: passed ? "dark" : "light", passed});
    const candidates = [
      {name: "Restored", trials: [trial("localA", true), trial("localB", true)]},
      {name: "Lost", trials: [trial("localB", false), trial("localA", false)]},
      {name: "Disagreement", trials: [trial("localA", true), trial("localB", false)]},
      {name: "Incomplete", trials: [trial("localA", true)]},
      {name: "Missing verdict", trials: [{worker:"localA",restored:"dark"}, {worker:"localB",restored:"dark"}]},
    ];
    render(<Report record={{...preview, operation: {kind: "rehearse", fixture: "theme"}, report: {candidates}}} />);
    const table = within(screen.getByRole("table", {name: "Storage designs"}));
    expect(table.getByRole("columnheader", {name: "Restored choice"})).toBeVisible();
    expect(table.queryByText("Migration")).toBeNull();
    expect(table.getByRole("row", {name: /Restored Dark Dark Yes/})).toBeVisible();
    expect(table.getByRole("row", {name: /Lost Light Light No/})).toBeVisible();
    for (const name of ["Disagreement", "Incomplete", "Missing verdict"]) {
      const row = table.getByRole("row", {name: new RegExp("^" + name)});
      expect(within(row).getAllByRole("cell").at(-1)).toHaveTextContent("Unknown");
    }
  });

  it("respects an inconclusive core verdict and checks the locked rows before confirming restoration", () => {
    const result = {restored: "dark", expected: "dark", passed: true};
    const typed = {...result, worker: "localA", locked: {resolved: "light", choice: "dark"}};
    const patch = {...result, worker: "localB", locked: {choice: "dark", resolved: "light"}};
    const mismatch = {...patch, locked: {choice: "light", resolved: "light"}};
    const candidates: Array<{ name: string; restoredChoice?: boolean | null; trials: typeof typed[] }> = [
      {name: "Confirmed", restoredChoice: true, trials: [typed, patch]},
      {name: "Inconclusive", restoredChoice: null, trials: [typed, patch]},
      {name: "Different rows", restoredChoice: null, trials: [typed, mismatch]},
      {name: "Conflicting verdict", restoredChoice: false, trials: [typed, patch]},
      {name: "Invalid proof", restoredChoice: true, trials: [typed, mismatch]},
      {name: "Legacy mismatch", trials: [typed, mismatch]},
    ];
    render(<Report record={{...preview, operation: {kind: "rehearse", fixture: "theme"}, report: {candidates}}} />);
    const table = within(screen.getByRole("table", {name: "Storage designs"}));
    expect(table.getByRole("row", {name: "Confirmed Dark Dark Yes"})).toBeVisible();
    for (const candidate of candidates.slice(1)) {
      expect(table.getByRole("row", {name: `${candidate.name} Dark Dark Unknown`})).toBeVisible();
    }
  });

  it("shows contradictory requirements, both rehearsal trials and the first offline failure", () => {
    const {rerender} = render(<Report record={{...preview, operation: {kind: "combine", fixture: "theme", behaviors: ["offlineAccess","immediatePolicy"]},
      report: {outcome: "decision", reason: "Offline conflict", patch: null, checks: [], counterexample: {
        steps: ["Save an explicit choice", "Disconnect", "Change the organization default", "Read the setting"],
        requirements: [
          {behavior: "offlineAccess", online: false, expected: "dark", actual: null, passed: false},
          {behavior: "immediatePolicy", online: false, expected: null, actual: null, passed: true},
        ],
      }}}} />);
    expect(screen.getByText("Disconnect")).toBeVisible();
    expect(screen.getByText("Allow offline access · Failed")).toBeVisible();
    expect(screen.getByText("Enforce policy immediately · Passed")).toBeVisible();
    const conflict = within(screen.getByRole("table", {name: "Conflicting requirements"}));
    expect(conflict.getByRole("row", {name: "Allow offline access Dark Unavailable"})).toBeVisible();
    rerender(<Report record={{...preview, operation: {kind: "rehearse", fixture: "theme"},
      report: {candidates: [{name:"Source flag", trials:[{worker:"localA",restored:"dark"},{worker:"localB",restored:"light"}]}]}}} />);
    expect(screen.getByText("Source flag")).toBeVisible();
    expect(screen.getByText("Light")).toBeVisible();
    rerender(<Report record={{...preview, operation: {kind: "stress", fixture: "theme"},
      report: {firstFailure:1, attempts:[{offlineUpdates:1, observations:["dark","dark"],expected:"light"}]}}} />);
    expect(screen.getByText("First failure after 1 missed update.")).toBeVisible();
  });
});