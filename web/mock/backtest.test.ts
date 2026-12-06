import { describe, expect, it } from "vitest";
import type { BacktestEstimate } from "../src/generated/BacktestEstimate.ts";
import type { BacktestSettings } from "../src/generated/BacktestSettings.ts";
import type { BacktestStartView } from "../src/generated/BacktestStartView.ts";
import { createMockApi } from "./api.ts";

/** The start input the mock serves for each state the backtest page draws. */
const view = (scenario: string): BacktestStartView => {
  const api = createMockApi();
  api.reset(scenario as Parameters<typeof api.reset>[0]);
  const answer = api.handle("GET", "/api/crew/backtest/start-view?project=p-app");
  expect(answer.status).toBe(200);
  return answer.body as BacktestStartView;
};

describe("the reviewer backtest mock (slice 4n + pass 505)", () => {
  it("serves a finished last run with three lanes and a budget for each engine", () => {
    const run = view("crew-backtest").run;
    expect(run).not.toBeNull();
    expect(run?.lanes).toHaveLength(3);
    expect(run?.budgets).toHaveLength(3);
    expect(run?.lanes.every((lane) => lane.kind === "review")).toBe(true);
  });

  it("serves a lane whose kind was not recorded", () => {
    expect(view("crew-backtest-kind-none").run?.lanes.map((lane) => lane.kind)).toEqual(["review", "review", null]);
  });

  it("serves three lanes with budgets for only two engines", () => {
    const run = view("crew-backtest-budget-none").run;
    expect(run?.lanes.map((lane) => lane.engine)).toEqual(["claude", "codex", "opencode"]);
    expect(run?.budgets.map((entry) => entry.engine)).toEqual(["claude", "codex"]);
  });

  it("serves no run and unconfigured settings for a project that never ran a backtest", () => {
    expect(view("crew-backtest-none")).toEqual({
      project: "p-app",
      run: null,
      settings: { project: "p-app", configured: false, history_days: 180, lanes: [], budgets: [] },
    });
  });

  it("serves a failed last run in any state", () => {
    expect(view("crew-backtest-failed").run?.state).toBe("failed");
    expect(view("crew-backtest-stopped").run?.state).toBe("stopped");
  });

  it("serves a stored run in progress, and allows stopping it", () => {
    const api = createMockApi();
    api.reset("crew-backtest-running");
    const answer = api.handle("GET", "/api/crew/backtest/estimate?project=p-app");
    expect(answer.body).toMatchObject({ running: "run-live" });
    expect((api.handle("GET", "/api/crew/backtest/start-view?project=p-app").body as BacktestStartView).run?.state).toBe("running");
    const stop = api.handle("POST", "/api/crew/backtest/run-live/stop", {});
    expect(stop.status).toBe(200);
    expect(stop.body).toMatchObject({ state: "stopped", stop_reason: "stopped by the person" });
  });

  it("reads and saves per-project settings, rejects money words, and computes over_budget at 365 days", () => {
    const api = createMockApi();
    api.reset("crew-backtest-none");
    const initial = api.handle("GET", "/api/crew/backtest/settings?project=p-app");
    expect(initial.status).toBe(200);
    expect((initial.body as BacktestSettings).configured).toBe(false);

    const bad = api.handle("POST", "/api/crew/backtest/settings", {
      project: "p-app",
      history_days: 180,
      lanes: [{ lane: "cost", engine: "claude", model: "sonnet-5-5", kind: "review" }],
      budgets: [{ engine: "claude", tokens: 100 }],
    });
    expect(bad.status).toBe(400);

    const saved = api.handle("POST", "/api/crew/backtest/settings", {
      project: "p-app",
      history_days: 365,
      lanes: [{ lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" }],
      budgets: [{ engine: "claude", tokens: 1_500_000 }],
    });
    expect(saved.status).toBe(200);
    expect((saved.body as BacktestSettings).configured).toBe(true);

    const est = api.handle("GET", "/api/crew/backtest/estimate?project=p-app").body as BacktestEstimate;
    expect(est.history_days).toBe(365);
    expect(est.over_budget).toEqual([
      { engine: "claude", estimated_tokens: 2_600_000, budget_tokens: 1_500_000, over_by_tokens: 1_100_000 },
    ]);

    const start = api.handle("POST", "/api/crew/backtest/start", {
      project: "p-app",
      lanes: [{ lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" }],
      budgets: [{ engine: "claude", tokens: 1_500_000 }],
    });
    expect(start.status).toBe(422);
  });
});
