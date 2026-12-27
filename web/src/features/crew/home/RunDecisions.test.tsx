import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects } from "../../../../mock/fixtures";
import { MOCK_CREW } from "../../../../mock/flow";
import type { FlowCrewList } from "../../../generated/FlowCrewList";
import type { FlowTaskGates } from "../../../generated/FlowTaskGates";
import type { FlowTaskList } from "../../../generated/FlowTaskList";
import { saveTextFile } from "../../../lib/download";
import { useConnection } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { holdFetch, wire } from "../../../wire.test-support";
import { buildActivityItems } from "./crewActivityModel";
import { CrewActivityTab } from "./CrewActivityTab";
import { decisionGroups, decisionNodes, decisionSource, decisionSvg } from "./decisionDiagramModel";
import { RunDiagramAction } from "./RunDiagram";

vi.mock("../../../lib/download", () => ({ saveTextFile: vi.fn() }));

const projectId = "p-app";
const path = "/api/crew/flow/tasks/task-invoice/gates";
const ready = { data: projects, error: null, loading: false };
const button = (name: string) => screen.getByRole("button", { name });
const firstDecision = "Checks · Pass · Automated · 2026-11-07 13:25:00 UTC";
let api: ReturnType<typeof installMockFetch>;

function item(ambiguous = false) {
  const { crews } = api.handle("GET", "/api/crew/flow/crews").body as FlowCrewList;
  const { tasks } = api.handle("GET", "/api/crew/flow/tasks?crew=" + MOCK_CREW).body as FlowTaskList;
  const rows = ambiguous ? [...crews, { ...crews[0]!, id: "other" }] : crews;
  return buildActivityItems(rows, null, { flowTasksByCrew: { [MOCK_CREW]: tasks, other: tasks } })[0]!;
}

function activity({ trusted = true, ambiguous = false, listed = true } = {}) {
  const { crews } = api.handle("GET", "/api/crew/flow/crews").body as FlowCrewList;
  return <CrewActivityTab project={{ ...projects[0]!, trusted, is_git: false }} bgRead={null}
    flowCrews={{ status: "ready", data: listed ? crews : [], error: null, refreshing: false,
      reload: vi.fn(), reloadNow: vi.fn(), refreshQuietly: vi.fn(), setData: vi.fn() }}
    activityData={{ items: [item(ambiguous)], flowTasksError: null, loading: false, unavailable: 0,
      hasMore: false, truncated: false, loadOlder: vi.fn(), reload: vi.fn() }} />;
}

function respond(patch: Partial<FlowTaskGates>) {
  const original = api.handle("GET", path).body as FlowTaskGates;
  vi.mocked(fetch).mockResolvedValueOnce(Response.json({ ...original, ...patch }));
}

beforeEach(() => {
  api = installMockFetch();
  api.reset("crew-decisions");
  navigate({ name: "crew", tab: "activity", repo: projectId });
  useConnection.setState({ crewPreview: true, remote: false, offline: false, serviceDown: false });
  useWorkspace.setState({ projects: ready });
  vi.mocked(saveTextFile).mockClear();
});

afterEach(() => {
  act(() => useConnection.setState({ crewPreview: false, remote: false }));
  vi.unstubAllGlobals();
});

async function open() {
  const user = userEvent.setup();
  render(<RunDiagramAction item={item()} projectId={projectId} />);
  expect(wire()).toEqual([]);
  await user.click(button("Diagram this run"));
  return user;
}

it("never requests a sequence without a unique Flow crew and a trusted local Crew context", () => {
  const hidden = () => expect(screen.queryByRole("button", { name: "Diagram this run" })).toBeNull();
  const view = render(activity({ ambiguous: true }));
  hidden();
  act(() => useConnection.setState({ remote: true }));
  view.rerender(activity());
  hidden();
  act(() => useConnection.setState({ remote: false, crewPreview: false }));
  hidden();
  view.rerender(activity({ trusted: false }));
  act(() => useConnection.setState({ crewPreview: true }));
  hidden();
  view.rerender(activity({ listed: false }));
  hidden();
  view.rerender(activity());
  expect(button("Diagram this run")).toBeEnabled();
  expect(wire().filter((call) => call.path === path)).toEqual([]);
});

it("discards late gate responses on trust loss and never exports evidence from a superseded request", async () => {
  const pending = holdFetch("GET", path);
  const view = render(activity());
  await userEvent.setup().click(button("Diagram this run"));
  await waitFor(() => expect(wire().filter((call) => call.path === path)).toEqual([{ method: "GET", path }]));
  view.rerender(activity({ trusted: false }));
  await act(async () => pending.release());
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByRole("button", { name: firstDecision })).toBeNull();
  expect(screen.queryByRole("button", { name: "Export SVG" })).toBeNull();
  expect(saveTextFile).not.toHaveBeenCalled();
});

it.each([{ task: "different" }, { crew: "different" }])("rejects a cross-scope response %j", async (scope) => {
  respond(scope);
  await open();
  expect(await screen.findByText("Decision evidence unavailable for this task.")).toBeVisible();
  expect(screen.queryByRole("button", { name: firstDecision })).toBeNull();
  expect(screen.queryByRole("button", { name: "Export SVG" })).toBeNull();
  expect(document.body).not.toHaveTextContent("Correctness");
  expect(wire()).toEqual([{ method: "GET", path }]);
});

it("eng2-run-decisions: shows only the matching gate evidence, with edits local to the regenerated diagram", async () => {
  const user = await open();
  const dialog = within(screen.getByRole("dialog", { name: "Run diagram" }));
  const sequence = await dialog.findByRole("region", { name: "Decision sequence" });
  expect(sequence).toHaveTextContent("Checks · Pass");
  expect(sequence).toHaveTextContent("Review · Fail");
  expect(sequence).toHaveTextContent("Same time · order unknown");
  expect(sequence).toHaveTextContent("Time unknown");
  expect(wire()).toEqual([{ method: "GET", path }]);
  await user.click(button(firstDecision));
  const details = dialog.getByRole("region", { name: "Decision evidence" });
  expect(details).toHaveFocus();
  expect(details).toHaveTextContent("Checks");
  expect(details).toHaveTextContent("2026-11-07T13:25:00Z");
  expect(details).not.toHaveTextContent("Correctness");
  await user.click(button("Back to diagram"));
  await user.click(dialog.getByText("Edit labels"));
  fireEvent.change(dialog.getByLabelText("Decision 1 label"), { target: { value: "Invoice checks" } });
  await user.click(button("Regenerate"));
  expect(dialog.getByLabelText("Decision 1 label")).toHaveValue("Invoice checks");
  expect(dialog.getByRole("region", { name: "Decision sequence" })).toHaveTextContent("Invoice checks");
  expect(button("Invoice checks · Pass · Automated · 2026-11-07 13:25:00 UTC")).toBeVisible();
  await user.click(dialog.getByText("Mermaid source"));
  expect(dialog.getByText("Mermaid source").parentElement).toHaveTextContent("Invoice checks");
  await user.click(button("Export SVG"));
  expect(saveTextFile).toHaveBeenCalledTimes(1);
  expect(vi.mocked(saveTextFile).mock.calls[0]![1]).toContain("Invoice checks");
  expect(wire()).toEqual([{ method: "GET", path }]);
});

it("includes visible outcome text in decision button accessible names and keeps tied or repeated stages distinct", async () => {
  const base = (api.handle("GET", path).body as FlowTaskGates).gates[0]!;
  respond({
    gates: [
      { ...base, stage: "checks", outcome: "pass", decider: "code", at: "2026-11-07T13:25:00Z" },
      { ...base, stage: "review", outcome: "fail", decider: "finding", at: "2026-11-07T13:29:00Z" },
      { ...base, stage: "review", outcome: "fail", decider: "finding", at: "2026-11-07T13:29:00Z" },
      { ...base, stage: "checks", outcome: "pass", decider: "code", at: "2026-11-07T13:35:00Z" },
    ],
  });
  await open();
  const sequence = await within(screen.getByRole("dialog", { name: "Run diagram" })).findByRole("region", { name: "Decision sequence" });
  const buttons = within(sequence).getAllByRole("button");
  const names = buttons.map((node) => node.getAttribute("aria-label"));
  expect(names).toEqual([
    "Checks · Pass · Automated · 2026-11-07 13:25:00 UTC",
    "Review · Fail · Finding · 2026-11-07 13:29:00 UTC (1 of 2)",
    "Review · Fail · Finding · 2026-11-07 13:29:00 UTC (2 of 2)",
    "Checks · Pass · Automated · 2026-11-07 13:35:00 UTC",
  ]);
  expect(new Set(names).size).toBe(buttons.length);
  for (const node of buttons) {
    expect(node.getAttribute("aria-label")).not.toMatch(/decision \d/i);
  }
});

it("signals partial history without including service reasons, source code or links in diagram exports", async () => {
  const original = api.handle("GET", path).body as FlowTaskGates;
  const attack = '"]\nclick D1 "https://example.org"\n%%{init}%%\n<foreignObject>';
  respond({ truncated: true, gates: original.gates.map((gate) => ({
    ...gate, lane: attack, rule: attack, reason: "Withheld sensitive reason",
  })) });
  const user = await open();
  const dialog = within(screen.getByRole("dialog", { name: "Run diagram" }));
  expect(await dialog.findByText("Partial history · Some decisions are missing.")).toBeVisible();
  await user.click(button(firstDecision));
  expect(document.body).not.toHaveTextContent("Withheld sensitive reason");
  await user.click(button("Back to diagram"));
  await user.click(dialog.getByText("Edit labels"));
  fireEvent.change(dialog.getByLabelText("Decision 1 label"), { target: { value: attack } });
  await user.click(button("Regenerate"));
  await user.click(dialog.getByText("Mermaid source"));
  const source = dialog.getByText("Mermaid source").parentElement!.querySelector("pre")!.textContent!;
  expect(source).toContain("Partial history · Some decisions are missing.");
  expect(source).not.toMatch(/Withheld sensitive reason|%%|https:|<foreignObject|^\s*click\b/im);
  await user.click(button("Export SVG"));
  const output = vi.mocked(saveTextFile).mock.calls[0]![1];
  expect(output).toContain("Partial history · Some decisions are missing.");
  expect(output).not.toMatch(/Withheld sensitive reason|https:|<foreignObject|%%/i);
  const svg = new DOMParser().parseFromString(output, "image/svg+xml");
  expect(svg.documentElement.localName).toBe("svg");
  for (const node of svg.querySelectorAll("*")) {
    expect(["svg", "title", "path", "text", "rect"]).toContain(node.localName);
    for (const attr of node.getAttributeNames()) expect(attr).not.toMatch(/^on|href|style/i);
  }
});

it("sorts by instant, groups equivalent offsets, and separates missing times from recorded order", () => {
  const { gates } = api.handle("GET", path).body as FlowTaskGates;
  const groups = decisionGroups([
    ...gates, { ...gates[0]!, at: "2026-11-07T14:29:00+01:00" },
    { ...gates[0]!, at: "not a timestamp" },
  ]);
  expect(groups).toHaveLength(3);
  expect(groups[0]!.rows.map(({ gate }) => gate.at)).toEqual(["2026-11-07T13:25:00Z"]);
  expect(groups[1]!.rows.map(({ gate }) => gate.lane)).toEqual(["Docs", "Correctness", "Docs"]);
  expect(groups[2]!.time).toBeNull();
  expect(groups[2]!.rows.map(({ gate }) => gate.at)).toEqual(["", "not a timestamp"]);
});

it("keeps sub-millisecond differences, marks ties and exports no inferred edge for undated events", () => {
  const gate = (api.handle("GET", path).body as FlowTaskGates).gates[0]!;
  const groups = decisionGroups([
    "2026-11-07T13:29:00.000000002Z", "2026-11-07T13:29:00.000000001Z",
    "2026-11-07T13:29:00.000000002Z", "2026-02-30T13:29:00Z", "2026-11-07T13:29:00",
  ].map((at) => ({ ...gate, at, reason: "Private notes" })));
  const nodes = decisionNodes(groups, new Map([[1, "First check"]]));
  expect(nodes.map((group) => group.stamp)).toEqual([
    "2026-11-07 13:29:00.000000001 UTC", "2026-11-07 13:29:00.000000002 UTC", "Time unknown",
  ]);
  expect(nodes.map((group) => group.tied)).toEqual([false, true, false]);
  expect(nodes[0]!.rows[0]).toMatchObject({ index: 1, number: 1, label: "First check", actor: "Automated", outcome: "Pass" });
  const source = decisionSource(nodes);
  expect(source.split("\n").filter((line) => line.includes("-->")).map((line) => line.trim())).toEqual(["G0 --> G1"]);
  for (const text of [source, decisionSvg(nodes)]) {
    expect(text).toContain("Same time · order unknown");
    expect(text).toContain("Time unknown");
    expect(text).not.toContain("Private notes");
  }
});

it("offers explicit retry on read failure without treating a missing response as an empty history", async () => {
  api.fail(path, 1, 500, "internal", "Private upstream detail", "GET");
  const user = await open();
  expect(await screen.findByRole("alert")).toHaveTextContent("Decision evidence unavailable for this task.");
  expect(document.body).not.toHaveTextContent("Private upstream detail");
  expect(screen.queryByText("No recorded decisions.")).toBeNull();
  expect(wire()).toEqual([{ method: "GET", path }]);
  respond({ gates: [] });
  await user.click(button("Retry"));
  expect(await screen.findByText("No recorded decisions.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Export SVG" })).toBeNull();
  expect(wire()).toEqual([{ method: "GET", path }, { method: "GET", path }]);
});

it("keeps the original assigned bot evidence separate and waits to fetch until decisions are requested", async () => {
  const user = userEvent.setup();
  const assignment = { ...item(), bots: [{
    id: "reviewer", threadId: "t-done", workerThreadId: "t-invoice-dates", reportedTaskId: "task-invoice",
    name: "Reviewer", role: "review" as const, botRole: "reviewer" as const, status: "done" as const, summary: null,
  }] };
  render(<RunDiagramAction item={assignment} projectId={projectId} />);
  await user.click(button("Diagram this run"));
  expect(screen.getByRole("link", { name: /Open evidence for Reviewer/ })).toHaveAttribute("href", "#/threads/t-invoice-dates");
  expect(wire()).toEqual([]);
  await user.click(button("Decision sequence"));
  expect(await screen.findByRole("region", { name: "Decision sequence" })).toBeVisible();
  expect(wire()).toEqual([{ method: "GET", path }]);
  await user.click(button("Assignments"));
  expect(screen.getByRole("region", { name: "Assignment diagram" })).toBeVisible();
});

it("clears the briefing receipt on trust loss and keeps records unavailable remotely", async () => {
  const briefing = "/api/crew/projects/p-app/briefing";
  const pending = holdFetch("GET", briefing);
  const view = render(activity());
  await waitFor(() => expect(wire().filter((call) => call.path === briefing)).toHaveLength(1));
  expect(screen.getByText("While you were away")).toBeVisible();
  view.rerender(activity({ trusted: false }));
  await act(async () => pending.release());
  expect(screen.queryByText("While you were away")).toBeNull();
  act(() => useConnection.setState({ remote: true }));
  view.rerender(activity());
  expect(screen.queryByText("While you were away")).toBeNull();
  expect(wire().filter((call) => call.path === briefing)).toHaveLength(1);
});
