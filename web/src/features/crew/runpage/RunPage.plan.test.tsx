// Frame `runpage-plan-long`: the Plan section shows the first eight steps of the worker's own plan and one button naming the
// real count that reveals the rest. The service sends the plan; the page never draws a step it was not sent.
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { FlowRunStep } from "../../../generated/FlowRunStep";
import { useUi } from "../../../product/state/ui";
import { runPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { runPageModel } from "./runExport";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "task not found" }, 404))));
  useUi.setState({ toasts: [] });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

const steps = (n: number, status: FlowRunStep["status"] = "completed"): FlowRunStep[] =>
  Array.from({ length: n }, (_, at) => ({ step: `Step number ${at + 1}`, engine: at % 2 === 0 ? "claude" : "codex", status }));

const draw = async (plan: FlowRunStep[] | undefined) => {
  vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage(plan === undefined ? {} : { plan })))));
  const view = render(<RunPage detail={taskDetail()} pull={142} />);
  await screen.findByText("pnpm lint");
  return view;
};
const plan = () => within(screen.getByLabelText("Plan"));

it("runpage-plan-long: a long plan shows its first eight steps with their engine and state", async () => {
  await draw(steps(14));
  expect(plan().getAllByRole("listitem")).toHaveLength(8);
  expect(plan().getByText("Step number 1")).toBeVisible();
  expect(plan().getByText("Step number 8")).toBeVisible();
  expect(plan().queryByText("Step number 9")).toBeNull();
  expect(plan().getAllByText("claude")).toHaveLength(4);
  expect(plan().getAllByText("codex")).toHaveLength(4);
  expect(plan().getAllByText("Done")).toHaveLength(8);
  expect(plan().getByText("14 steps · all done")).toBeVisible();
  expect(screen.queryByText("No plan was reported.")).toBeNull();
});

it("runpage-plan-long: the button names the real step count, not a fixed one", async () => {
  await draw(steps(11));
  expect(screen.getByRole("button", { name: "Show all 11 steps" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /Show all 14 steps/ })).toBeNull();
});

it("runpage-plan-long: show all reveals the rest in the same list", async () => {
  await draw(steps(14, "pending"));
  const list = plan().getByRole("list");
  await userEvent.click(screen.getByRole("button", { name: "Show all 14 steps" }));
  expect(plan().getByRole("list")).toBe(list);
  expect(plan().getAllByRole("listitem")).toHaveLength(14);
  expect(plan().getByText("Step number 14")).toBeVisible();
  expect(plan().getByText("14 steps · 0 done")).toBeVisible();
  expect(screen.getByRole("button", { name: "Show fewer steps" })).toHaveAttribute("aria-expanded", "true");
  await userEvent.click(screen.getByRole("button", { name: "Show fewer steps" }));
  expect(plan().getAllByRole("listitem")).toHaveLength(8);
});

it("runpage-plan-long: eight or fewer steps are all shown and there is no button", async () => {
  await draw(steps(8));
  expect(plan().getAllByRole("listitem")).toHaveLength(8);
  expect(screen.queryByRole("button", { name: /Show all/ })).toBeNull();
});

it("runpage-plan-long: a plan of nine steps gets the button", async () => {
  await draw(steps(9));
  expect(plan().getAllByRole("listitem")).toHaveLength(8);
  expect(screen.getByRole("button", { name: "Show all 9 steps" })).toBeVisible();
});

it("runpage-plan-long: no plan from the engine says so and draws no steps", async () => {
  await draw(undefined);
  expect(plan().getByText("No plan was reported.")).toBeVisible();
  expect(plan().queryAllByRole("listitem")).toHaveLength(0);
  expect(screen.queryByRole("button", { name: /Show all/ })).toBeNull();
  expect(screen.queryByTitle("Nothing stores a task's plan steps")).toBeNull();
});

it("runpage-plan-long: an empty plan is no plan", async () => {
  await draw([]);
  expect(plan().getByText("No plan was reported.")).toBeVisible();
});

it("runpage-plan-long: the page keeps at most 30 steps of 200 characters, drops an empty one and cleans each again", () => {
  const long = steps(34);
  long[0] = { step: `${"w".repeat(260)}`, engine: "claude", status: "running" };
  long[1] = { step: "Use key=sk-live-AAAAAAAAAAAAAAAAAAAA now", engine: "codex", status: "weird" as FlowRunStep["status"] };
  long[2] = { step: "   ", engine: "claude", status: "completed" };
  const model = runPageModel(taskDetail(), "2026-11-07T15:00:00Z", runPage({ plan: long }));
  const kept = model.plan ?? [];
  expect(kept).toHaveLength(29);
  expect(kept[0]?.text.length).toBeLessThanOrEqual(200);
  expect(kept[0]?.status).toBe("running");
  expect(kept[1]?.status).toBe("pending");
  expect(kept[1]?.text).not.toContain("sk-live-AAAAAAAAAAAAAAAAAAAA");
  expect(kept[2]?.text).toBe("Step number 4");
});

it("runpage-plan-long: the Plan section is not Planned any more, and no run read keeps the old line", async () => {
  const { container } = await draw(steps(3));
  expect(container.textContent).not.toContain("Nothing stores a task's plan steps");
  expect(runPageModel(taskDetail(), "2026-11-07T15:00:00Z").plan).toBeNull();
  expect(runPageModel(taskDetail(), "2026-11-07T15:00:00Z", runPage({ plan: steps(1) })).planned).not.toContain("Plan");
});
