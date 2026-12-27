import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { saveTextFile } from "../../../lib/download";
import { buildActivityItems } from "./crewActivityModel";
import { RunDiagramAction } from "./RunDiagram";
import { diagramLayout, diagramNodes, diagramSource, diagramSvg, reportedAssignments } from "./runDiagramModel";

vi.mock("../../../lib/download", () => ({ saveTextFile: vi.fn() }));

function report(id: string, patch: Partial<DelegatedBotSummary> = {}): DelegatedBotSummary {
  return {
    thread_id: "session", bot_id: id, bot_name: "Reviewer", role: "reviewer",
    face_shape: "arch", face_color: "green", state: "dormant", status_label: "Done",
    queue_depth: 0, active_task_id: "task-invoice", worker_thread_id: `worker-${id}`, ...patch,
  };
}

const row = (...bots: DelegatedBotSummary[]) => buildActivityItems([], null, {
  threadBots: { session: bots }, threadTitles: { session: "Check invoice dates" },
})[0]!;

it("requires a channel-matched assignment and never infers edges from role, time, outcome or title", () => {
  const unassigned = row(report("dates", { active_task_id: null }));
  const mismatched = row(report("dates", { thread_id: "other" }));
  render(<RunDiagramAction item={unassigned} />);
  expect(screen.queryByRole("button")).toBeNull();
  expect(mismatched).toBeUndefined();
  const assigned = row(report("dates"), report("dates"), report("other", { active_task_id: "another" }));
  expect(reportedAssignments(assigned)).toHaveLength(1);
  expect(reportedAssignments({ ...assigned, taskId: "elsewhere" })).toEqual([]);
});

it("eng2-run-diagram: keeps edits on regeneration and links to each worker’s evidence", async () => {
  const user = userEvent.setup();
  const first = report("dates");
  const second = report("fixture", { status_label: "Failed", last_error: "CSV fixture mismatch." });
  const { rerender } = render(<RunDiagramAction item={row(first, second)} />);
  await user.click(screen.getByRole("button", { name: "Diagram this run" }));
  const dialog = within(screen.getByRole("dialog", { name: "Run diagram" }));
  const visual = dialog.getByRole("img", { name: /Check invoice dates.*Reviewer 1 · Done.*Reviewer 2 · Failed/ });
  expect(visual.querySelectorAll("path[d]:not([d=''])")).toHaveLength(2);
  expect(visual).toHaveTextContent("Reviewer 1");
  expect(visual).toHaveTextContent("Reviewer 2");
  expect(dialog.getByRole("region", { name: "Assignment diagram" })).toHaveAttribute("tabindex", "0");
  expect(dialog.getByText("Mermaid source").parentElement).not.toHaveAttribute("open");
  const links = dialog.getAllByRole("link");
  expect(links[0]).toHaveAttribute("href", "#/threads/worker-dates");
  expect(links[1]).toHaveAttribute("href", "#/threads/worker-fixture");
  await user.click(dialog.getByText("Edit labels"));
  const input = dialog.getByLabelText("Bot 1 label");
  await user.clear(input);
  await user.type(input, "Dates");
  rerender(<RunDiagramAction item={row(second, first)} />);
  await user.click(dialog.getByRole("button", { name: "Regenerate" }));
  expect(dialog.getByLabelText("Bot 2 label")).toHaveValue("Dates");
  expect(dialog.getByRole("img")).toHaveTextContent("Dates");
  await user.click(dialog.getByText("Mermaid source"));
  const source = dialog.getByText("Mermaid source").parentElement;
  expect(source).toHaveTextContent('T --- B0["Reviewer 2 · Failed"]');
  expect(source).toHaveTextContent('T --- B1["Dates · Done"]');
  await user.click(dialog.getByRole("button", { name: "Export SVG" }));
  expect(saveTextFile).toHaveBeenCalledWith("crew-run.svg", expect.stringContaining(">Dates</text>"), "image/svg+xml;charset=utf-8");
});

it("keeps report text out of Mermaid syntax and builds exports exclusively from drawing primitives", () => {
  const attempt = '"]\nclick B0 "https://example.org"\n%%{init: {}}%%\n<foreignObject>';
  const nodes = diagramNodes(attempt, reportedAssignments(row(report("a"))), new Map());
  expect(diagramSource(nodes).split("\n")).toHaveLength(3);
  expect(diagramSource(nodes)).not.toMatch(/%%|<|https:/);
  const svg = new DOMParser().parseFromString(diagramSvg(nodes), "image/svg+xml");
  expect(svg.documentElement.localName).toBe("svg");
  const allowed = new Set(["svg", "title", "path", "text", "rect"]);
  for (const node of svg.querySelectorAll("*")) {
    expect(allowed.has(node.localName)).toBe(true);
    for (const attr of node.getAttributeNames()) expect(attr).not.toMatch(/^on|href|style/i);
  }
  expect(svg.querySelector("path")?.getAttribute("d")).toBeTruthy();
});

it("wraps long task and bot labels without dropping characters or overlapping boxes", () => {
  const long = "報".repeat(60);
  const { boxes, height } = diagramLayout({ task: long, bots: [
    { label: long, status: "Waiting on you" }, { label: "Review", status: "Done" },
  ] });
  const [task, first, second] = boxes;
  expect(task!.text.map(({ line }) => line).join("")).toBe(long);
  expect(first!.text.map(({ line }) => line).join("")).toBe(long + "Waiting on you");
  expect(first!.y + first!.height / 2).toBeLessThan(second!.y - second!.height / 2);
  expect(second!.y + second!.height / 2).toBeLessThan(height);
});

it("shows readable assignments and evidence when the browser cannot draw SVG", async () => {
  const user = userEvent.setup();
  vi.stubGlobal("SVGSVGElement", undefined);
  try {
    render(<RunDiagramAction item={row(report("dates"))} />);
    await user.click(screen.getByRole("button", { name: "Diagram this run" }));
    const drawing = within(screen.getByRole("region", { name: "Assignment diagram" }));
    expect(drawing.getByRole("status")).toHaveTextContent("Diagram preview unavailable");
    expect(drawing.getByRole("listitem")).toHaveTextContent("Reviewer · Done");
    expect(screen.getByRole("link", { name: /Open evidence/ })).toHaveAttribute("href", "#/threads/worker-dates");
    expect(screen.getByRole("button", { name: "Export SVG" })).toBeEnabled();
  } finally {
    vi.unstubAllGlobals();
  }
});

it("keeps relationship link aria-label aligned with visible label for both worker evidence and source threads", async () => {
  const user = userEvent.setup();
  const withWorker = report("dates", { bot_name: "Reviewer", worker_thread_id: "worker-dates" });
  const sourceOnly = report("source", { bot_name: "Builder", worker_thread_id: null });
  render(<RunDiagramAction item={row(withWorker, sourceOnly)} />);
  await user.click(screen.getByRole("button", { name: "Diagram this run" }));
  const dialog = within(screen.getByRole("dialog", { name: "Run diagram" }));
  const evidenceLink = dialog.getByRole("link", { name: "Open evidence for Reviewer, relationship 1" });
  expect(evidenceLink).toHaveTextContent("Open evidence");
  expect(evidenceLink).toHaveAttribute("href", "#/threads/worker-dates");
  const sourceLink = dialog.getByRole("link", { name: "Open source thread for Builder, relationship 2" });
  expect(sourceLink).toHaveTextContent("Open source thread");
  expect(sourceLink).toHaveAttribute("href", "#/threads/session");
});

it("UX-182: scales SVG to fit narrow viewports without min-width clipping and keeps reviewer nodes and focus ring accessible", async () => {
  const user = userEvent.setup();
  render(<RunDiagramAction item={row(report("dates"), report("fixture", { status_label: "Failed" }))} />);
  await user.click(screen.getByRole("button", { name: "Diagram this run" }));
  const dialog = within(screen.getByRole("dialog", { name: "Run diagram" }));
  const svg = dialog.getByRole("img", { name: /Reviewer 1 · Done.*Reviewer 2 · Failed/ });
  expect(svg).toHaveAttribute("preserveAspectRatio", "xMidYMid meet");
  expect(svg.querySelectorAll("rect")).toHaveLength(3);
  expect(dialog.getByRole("region", { name: "Assignment diagram" })).toHaveAttribute("tabindex", "0");

  const css = readFileSync(join(process.cwd(), "src/features/crew/home/runDiagram.css"), "utf8");
  expect(css).not.toMatch(/\.run-drawing\s+svg[^{]*\{[^}]*min-width:\s*540px/);
  expect(css).toMatch(/\.run-drawing\s+svg[^{]*\{[^}]*width:\s*100%;[^}]*height:\s*auto;/);
  expect(css).toMatch(/\.run-drawing:focus-visible\s*\{[^}]*outline:/);
});
