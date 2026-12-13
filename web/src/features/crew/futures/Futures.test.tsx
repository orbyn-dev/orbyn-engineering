import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { useConnection } from "../../../product/state/connection";
import { FuturesAction } from "./Futures";
import { Report } from "./Report";
import { experimentBrief } from "./CopyBrief";
import { futuresApi } from "./api";

const base = "/api/crew/projects/p1/futures";
const preview: FuturesExperiment = {
  projectId: "p1", id: "ex1", status: "proposed", operation: {kind: "paradox", fixture: "theme"},
  revision: "a1b2c3", digest: "proof1", createdAt: "2026-12-13T01:00:00Z", updatedAt: "2026-12-13T01:00:00Z",
  dna: {available: true, profile: "limited", skills: [
    {name: "how", state: "selected", delivery: "tool", check: "Trace saved state"},
    {name: "orbyn-ui-design", state: "explicitOnly", delivery: "unavailable", check: "Compare screens", reason: "Excluded by the active profile"},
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

beforeEach(() => useConnection.setState({remote: false}));
afterEach(() => { vi.restoreAllMocks(); act(() => useConnection.setState({remote: false})); });

describe("Futures in a Team thread", () => {
  it("opens directly in setup and waits for a person to preview and replay", async () => {
    const calls = vi.spyOn(client, "request")
      .mockResolvedValueOnce(empty)
      .mockResolvedValueOnce(preview)
      .mockResolvedValueOnce(waiting)
      .mockResolvedValueOnce({...waiting, status: "recorded", decision: {choice: "preserve", digest: "proof1"},
        report: {...report, decisionReplay: {reason: "Matched the agreed rule.", pair}}});
    const user = await mount();
    const submit = await screen.findByRole("button", {name: "Preview experiment"});
    expect(screen.getByLabelText("Example")).toHaveValue("theme");
    expect(screen.getByText("Replays and decisions stay on this device.")).toBeVisible();
    expect(screen.queryByRole("button", {name: /enable|disable/i})).toBeNull();
    expect(calls).toHaveBeenCalledTimes(1);
    expect(calls).toHaveBeenCalledWith("GET", base, undefined, expect.any(AbortSignal));
    await user.click(submit);
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation: preview.operation});
    expect(calls).toHaveBeenCalledTimes(2);
    await user.click(screen.getByText("Skills · 1 selected"));
    expect(screen.getByText("Excluded by the active profile")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Run replay"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/start`, {digest: "proof1"});
    const table = await screen.findByRole("table", {name: "Two histories"});
    expect(within(table).getByText("Keep choices")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Reset default"}));
    expect(within(table).getByText("Saved value")).toBeVisible();
    await user.click(screen.getByRole("button", {name: "Change default to Light"}));
    await user.selectOptions(screen.getByLabelText("Your decision"), "preserve");
    await user.click(screen.getByRole("button", {name: "Save and replay"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/decide`, {digest: "proof1", choice: "preserve"});
    expect(await screen.findByText("Matched the agreed rule.")).toBeVisible();
    expect(screen.queryByLabelText("Your decision")).toBeNull();
    expect(screen.getByText(/Older records still/)).toBeVisible();
  });

  it("reopens a deferred question and preserves a custom rule on a stale write", async () => {
    const deferred = {...waiting, status: "deferred", decision: {choice: "defer", digest: "proof1"}};
    const calls = vi.spyOn(client, "request").mockResolvedValueOnce({...empty, experiments: [deferred]})
      .mockResolvedValueOnce(deferred).mockRejectedValueOnce(new Error("Review the new revision."))
      .mockResolvedValueOnce({...empty, experiments: [{...waiting, status: "stale"}]});
    const user = await mount();
    await user.click(await screen.findByRole("button", {name: /Workspace theme.*Deferred/}));
    await user.selectOptions(screen.getByLabelText("Your decision"), "custom");
    expect(screen.getByRole("button", {name: "Save decision"})).toBeDisabled();
    await user.type(screen.getByLabelText("Your rule"), "Ask on next launch");
    await user.click(screen.getByRole("button", {name: "Save decision"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/ex1/decide`, {digest: "proof1", choice: "custom", rule: "Ask on next launch"});
    expect(await screen.findByRole("alert")).toHaveTextContent("Review the new revision.");
    expect(screen.getByLabelText("Your rule")).toHaveValue("Ask on next launch");
    await user.click(screen.getByRole("button", {name: "Refresh"}));
    expect(await screen.findByText("Inputs changed")).toBeVisible();
    expect(screen.queryByLabelText("Your decision")).toBeNull();
  });

  it("keeps cancellation authoritative if an older start response arrives later", async () => {
    let finish!: (row: FuturesExperiment) => void;
    const pending = new Promise<FuturesExperiment>((resolve) => { finish = resolve; });
    const calls = vi.spyOn(client, "request").mockResolvedValueOnce(empty).mockResolvedValueOnce(preview)
      .mockReturnValueOnce(pending).mockResolvedValueOnce({...preview, status: "cancelled"});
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
    const calls = vi.spyOn(client, "request").mockResolvedValueOnce(empty).mockResolvedValueOnce({...preview, operation})
      .mockResolvedValueOnce(null);
    const user = await mount();
    await user.selectOptions(await screen.findByLabelText("Example"), "notifications");
    await user.selectOptions(screen.getByLabelText("Experiment"), "combine");
    await user.click(screen.getByLabelText("Keep personal choices"));
    expect(screen.getByRole("button", {name: "Preview experiment"})).toBeDisabled();
    await user.click(screen.getByLabelText("Enforce policy immediately"));
    await user.click(screen.getByRole("button", {name: "Preview experiment"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation});
    await user.click(screen.getByRole("button", {name: "Delete"}));
    expect(calls).toHaveBeenCalledTimes(2);
    await user.click(screen.getByRole("button", {name: "Delete permanently"}));
    expect(calls).toHaveBeenCalledWith("DELETE", `${base}/ex1`);
    expect(await screen.findByText("No saved experiments yet.")).toBeVisible();
    expect(screen.getByRole("button", {name: "Preview experiment"})).toBeEnabled();
    expect(calls).toHaveBeenCalledTimes(3);
  });

  it("withholds setup when the service refuses access and lets a person retry", async () => {
    const calls = vi.spyOn(client, "request").mockRejectedValueOnce(new Error("Trust this project first."))
      .mockResolvedValueOnce(empty);
    const user = await mount();
    expect(await screen.findByRole("alert")).toHaveTextContent("Trust this project first.");
    expect(screen.queryByLabelText("Example")).toBeNull();
    await user.click(screen.getByRole("button", {name: "Refresh"}));
    expect(await screen.findByLabelText("Example")).toHaveValue("theme");
    expect(calls.mock.calls.map(([method]) => method)).toEqual(["GET", "GET"]);
  });

  it("does not expose local experiments on remote connections or accept unsafe path segments", () => {
    useConnection.setState({remote: true});
    render(<FuturesAction projectId="p1" threadId="t1" />);
    expect(screen.queryByRole("button", {name: "Explore consequences"})).toBeNull();
    expect(() => futuresApi("..")).toThrow();
    expect(() => futuresApi("p1").inspect("other/project")).toThrow();
  });

  it("binds the model to the preview and copies a reproducible brief without posting it", async () => {
    const model = {
      label: "Team colors", storage: "resolvedAndOverride", behavior: "useOverride",
      settledPolicy: "explicitWins", hasLegacyRows: false,
    };
    const calls = vi.spyOn(client, "request").mockResolvedValueOnce(empty)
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
    await user.selectOptions(screen.getByLabelText("Saved state"), "resolvedAndOverride");
    await user.selectOptions(screen.getByLabelText("After restart"), "useOverride");
    await user.selectOptions(screen.getByLabelText("Agreed rule"), "explicitWins");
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
    expect(calls).toHaveBeenCalledTimes(3);
  });

  it("reports inaccessible model inputs without presenting a decision or claiming a pass", async () => {
    const record = {...preview, status: "inconclusive", report: {
      outcome: "inconclusive", reason: "A persistent source is inaccessible after restart.", historiesExamined: 0,
    }};
    vi.spyOn(client, "request").mockResolvedValueOnce({...empty, experiments: [record]}).mockResolvedValueOnce(record);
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
    const calls = vi.spyOn(client, "request").mockResolvedValueOnce({...empty, experiments: [conflict]})
      .mockResolvedValueOnce(conflict).mockResolvedValueOnce({...preview, operation});
    const user = await mount();
    await user.click(await screen.findByRole("button", {name: /Permissions.*Decision needed/}));
    await user.click(await screen.findByRole("button", {name: "Revise requirements"}));
    expect(screen.getByLabelText("Example")).toHaveValue("permissions");
    expect(screen.getByLabelText("Experiment")).toHaveValue("combine");
    expect(screen.getByLabelText("Keep personal choices")).toHaveFocus();
    expect(screen.getByLabelText("Keep personal choices")).not.toBeChecked();
    expect(screen.getByLabelText("Follow the organization default")).not.toBeChecked();
    expect(screen.getByLabelText("Allow offline access")).toBeChecked();
    expect(screen.getByLabelText("Enforce policy immediately")).toBeChecked();
    await user.click(screen.getByRole("button", {name: "Preview experiment"}));
    expect(calls).toHaveBeenCalledWith("POST", `${base}/preview`, {threadId: "t1", operation});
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
