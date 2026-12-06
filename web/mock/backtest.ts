import type { BacktestBudgetOverrun } from "../src/generated/BacktestBudgetOverrun.ts";
import type { BacktestEngineBudget } from "../src/generated/BacktestEngineBudget.ts";
import type { BacktestEstimate } from "../src/generated/BacktestEstimate.ts";
import type { BacktestLaneInput } from "../src/generated/BacktestLaneInput.ts";
import type { BacktestRun } from "../src/generated/BacktestRun.ts";
import type { BacktestSettings } from "../src/generated/BacktestSettings.ts";
import type { BacktestStartLane } from "../src/generated/BacktestStartLane.ts";
import type { BacktestStartRun } from "../src/generated/BacktestStartRun.ts";
import type { BacktestStartView } from "../src/generated/BacktestStartView.ts";
import type { MockResponse, Scenario } from "./api.ts";

/**
 * The reviewer backtest's mock (slice 4n + pass 505): estimate (with history_days and over_budget),
 * per-project settings (GET/POST), start-view, report, start (422 Unsupported until a live runner is attached),
 * and stop.
 */

const T = 1_793_923_200 + 16 * 3_600 + 2 * 60;
const MONEY_WORDS = new Set(["usd", "eur", "gbp", "dollar", "dollars", "cent", "cents", "cost", "price", "money", "spend", "currency"]);
const BUILDER_WORDS = new Set(["builder", "implementer", "coder", "author"]);

const hasBlockedWord = (text: string, words: Set<string>) =>
  text.toLowerCase().split(/[^a-z0-9]+/).some((w) => words.has(w));

const startLanes = (): BacktestStartLane[] => [
  { lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" },
  { lane: "correctness", engine: "codex", model: "gpt-5-5", kind: "review" },
  { lane: "security", engine: "opencode", model: "deepseek-v4", kind: "review" },
];

const settingsLanes = (): BacktestLaneInput[] =>
  startLanes().map((l) => ({ lane: l.lane, engine: l.engine, model: l.model, kind: l.kind ?? "review" }));

const startBudgets = (): BacktestEngineBudget[] => [
  { engine: "claude", tokens: 1_500_000 },
  { engine: "codex", tokens: 1_000_000 },
  { engine: "opencode", tokens: 500_000 },
];

const tokensPerPr = (engine: string): number => {
  if (engine === "codex") return 14_000;
  if (engine === "opencode") return 6_000;
  return 20_000;
};

const finished = (): BacktestRun => ({
  id: "run-4n",
  project: "p-app",
  state: "finished",
  budgets: startBudgets(),
  stop_reason: null,
  created_unix: T,
  finished_unix: T + 29 * 60,
  lanes: [
    {
      lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review", state: "done", tokens_used: 1_280_000,
      outcome: "scored", findings_n: 21, unresolved_n: 2,
      score: { recall: { numerator: 6, denominator: 9, permille: 666 }, precision: { numerator: 6, denominator: 21, permille: 285 }, escapes_n: 9, findings_n: 21, unmatched_n: 15 },
    },
    {
      lane: "correctness", engine: "codex", model: "gpt-5-5", kind: "review", state: "done", tokens_used: 896_000,
      outcome: "scored", findings_n: 17, unresolved_n: 0,
      score: { recall: { numerator: 5, denominator: 9, permille: 555 }, precision: { numerator: 5, denominator: 17, permille: 294 }, escapes_n: 9, findings_n: 17, unmatched_n: 12 },
    },
    {
      lane: "security", engine: "opencode", model: "deepseek-v4", kind: "review", state: "done", tokens_used: 396_000,
      outcome: "not_measured", findings_n: 9, unresolved_n: null, score: null,
    },
  ],
});

const stopped = (id = "run-stopped"): BacktestRun => ({
  ...finished(),
  id,
  state: "stopped",
  stop_reason: "stopped by the person",
  finished_unix: T + 18 * 60,
  lanes: finished().lanes.map((lane, index) => (index === 0 ? { ...lane, state: "stopped", tokens_used: 800_000, score: null, outcome: "unscored", unresolved_n: null } : lane)),
});

const runningRun = (): BacktestRun => ({
  ...finished(),
  id: "run-live",
  state: "running",
  stop_reason: null,
  finished_unix: null,
  lanes: finished().lanes.map((lane, index) => (index === 0 ? { ...lane, state: "running", tokens_used: 460_000, score: null, outcome: "unscored", unresolved_n: null } : lane)),
});

const startRun = (over: Partial<BacktestStartRun> = {}): BacktestStartRun => ({
  id: "run-4n",
  state: "finished",
  lanes: startLanes(),
  budgets: startBudgets(),
  ...over,
});

function defaultSettings(project: string, scenario: Scenario): BacktestSettings {
  if (scenario === "crew-backtest-none" || scenario === "crew-backtest-unset") {
    return { project, configured: false, history_days: 180, lanes: [], budgets: [] };
  }
  if (scenario === "crew-backtest-budget-none") {
    return { project, configured: true, history_days: 180, lanes: settingsLanes(), budgets: startBudgets().slice(0, 2) };
  }
  if (scenario === "crew-backtest-over-budget") {
    return { project, configured: true, history_days: 365, lanes: settingsLanes(), budgets: startBudgets() };
  }
  return { project, configured: true, history_days: 180, lanes: settingsLanes(), budgets: startBudgets() };
}

function queryLanes(params?: URLSearchParams): BacktestLaneInput[] {
  if (!params) return [];
  const entries = [...params.entries()];
  const lanes: BacktestLaneInput[] = [];
  for (const [k, v] of entries) {
    if (k === "lane") lanes.push({ lane: v, engine: "", model: "", kind: "review" });
    else if (k === "engine" && lanes.length > 0) lanes[lanes.length - 1]!.engine = v;
    else if (k === "model" && lanes.length > 0) lanes[lanes.length - 1]!.model = v;
    else if (k === "kind" && lanes.length > 0) lanes[lanes.length - 1]!.kind = v === "check" ? "check" : "review";
  }
  return lanes.filter((l) => l.lane && l.engine && l.model);
}

export function createBacktestMock() {
  let scenario: Scenario = "default";
  const saved = new Map<string, BacktestSettings>();
  const stoppedIds = new Set<string>();

  const settingsFor = (project: string) => saved.get(project) ?? defaultSettings(project, scenario);

  const estimateFor = (project: string, params?: URLSearchParams): BacktestEstimate => {
    const settings = settingsFor(project);
    const daysParam = params?.get("history_days");
    const historyDays = daysParam ? Number(daysParam) : settings.history_days;
    const explicitLanes = queryLanes(params);
    const lanesToUse = explicitLanes.length > 0 ? explicitLanes : settings.configured ? settings.lanes : [];
    const eligible =
      scenario === "crew-backtest-empty"
        ? 0
        : historyDays > 180
          ? 130
          : historyDays >= 180
            ? 64
            : Math.max(1, Math.round((64 * historyDays) / 180));
    const lanes = lanesToUse.map((l) => ({
      lane: l.lane,
      engine: l.engine,
      model: l.model,
      replays: eligible,
      estimated_tokens: l.kind === "check" ? 0 : eligible * tokensPerPr(l.engine),
    }));
    const byEngine = new Map<string, number>();
    for (const lane of lanes) byEngine.set(lane.engine, (byEngine.get(lane.engine) ?? 0) + lane.estimated_tokens);
    const over_budget: BacktestBudgetOverrun[] = settings.configured
      ? settings.budgets
          .filter((b) => (byEngine.get(b.engine) ?? 0) > b.tokens)
          .map((b) => {
            const est = byEngine.get(b.engine) ?? 0;
            return { engine: b.engine, estimated_tokens: est, budget_tokens: b.tokens, over_by_tokens: est - b.tokens };
          })
      : [];
    return {
      project,
      history_days: historyDays,
      outcome_days: 30,
      eligible_prs: eligible,
      lanes,
      outcomes_measured: true,
      running: scenario === "crew-backtest-running" ? "run-live" : null,
      over_budget,
    };
  };

  const startViewFor = (project: string): BacktestStartView => {
    const settings = settingsFor(project);
    if (scenario === "crew-backtest-none") return { project, run: null, settings };
    if (scenario === "crew-backtest-kind-none") {
      return { project, run: startRun({ lanes: startLanes().map((lane, index) => (index === 2 ? { ...lane, kind: null } : lane)) }), settings };
    }
    if (scenario === "crew-backtest-budget-none") return { project, run: startRun({ budgets: startBudgets().slice(0, 2) }), settings };
    if (scenario === "crew-backtest-failed") return { project, run: startRun({ state: "failed" }), settings };
    if (scenario === "crew-backtest-stopped") return { project, run: startRun({ id: "run-stopped", state: "stopped" }), settings };
    if (scenario === "crew-backtest-running") return { project, run: startRun({ id: "run-live", state: "running" }), settings };
    return { project, run: startRun(), settings };
  };

  return {
    reset(next: Scenario) {
      scenario = next;
      saved.clear();
      stoppedIds.clear();
    },
    handle(method: string, pathname: string, searchParams?: URLSearchParams, body?: unknown): MockResponse | null {
      if (!scenario.startsWith("crew-backtest")) return null;
      const project = searchParams?.get("project") ?? "p-app";

      if (method === "GET" && pathname === "/api/crew/backtest/estimate") {
        return { status: 200, body: estimateFor(project, searchParams) };
      }
      if (method === "GET" && pathname === "/api/crew/backtest/settings") {
        return { status: 200, body: settingsFor(project) };
      }
      if (method === "POST" && pathname === "/api/crew/backtest/settings") {
        const input = (body ?? {}) as Record<string, unknown>;
        const target = typeof input.project === "string" ? input.project : "p-app";
        const days = input.history_days === undefined || input.history_days === null ? 180 : Number(input.history_days);
        if (!Number.isInteger(days) || days < 1 || days > 365) {
          return { status: 400, body: { code: "invalid", message: "history_days must be from 1 to 365" } };
        }
        const lanes = Array.isArray(input.lanes) ? (input.lanes as BacktestLaneInput[]) : [];
        const budgets = Array.isArray(input.budgets) ? (input.budgets as BacktestEngineBudget[]) : [];
        if (lanes.length === 0 || budgets.length === 0) {
          return { status: 400, body: { code: "invalid", message: "a backtest needs at least one lane and one engine token budget" } };
        }
        for (const key of Object.keys(input)) {
          if (hasBlockedWord(key, MONEY_WORDS)) {
            return { status: 400, body: { code: "invalid", message: `${key} looks like money: a backtest budget is tokens per engine` } };
          }
        }
        for (const b of budgets) {
          if (!Number.isInteger(b.tokens) || b.tokens < 1 || hasBlockedWord(b.engine, MONEY_WORDS)) {
            return { status: 400, body: { code: "invalid", message: "every engine needs a positive token budget" } };
          }
        }
        for (const l of lanes) {
          if (hasBlockedWord(l.lane, BUILDER_WORDS) || hasBlockedWord(l.lane, MONEY_WORDS) || hasBlockedWord(l.engine, MONEY_WORDS)) {
            return { status: 400, body: { code: "invalid", message: "lane or engine name is not valid" } };
          }
        }
        const next: BacktestSettings = { project: target, configured: true, history_days: days, lanes, budgets };
        saved.set(target, next);
        return { status: 200, body: next };
      }
      if (method === "GET" && pathname === "/api/crew/backtest/start-view") {
        return { status: 200, body: startViewFor(project) };
      }
      if (method === "POST" && pathname === "/api/crew/backtest/start") {
        if (scenario === "crew-backtest-running") {
          return { status: 409, body: { code: "task_busy", message: "A backtest is already running." } };
        }
        return {
          status: 422,
          body: { code: "unsupported", message: "A backtest cannot run yet: no replay engine is connected. The estimate and the report are available." },
        };
      }
      const stopMatch = /^\/api\/crew\/backtest\/([^/]+)\/stop$/.exec(pathname);
      if (method === "POST" && stopMatch) {
        const id = decodeURIComponent(stopMatch[1] ?? "");
        if (id === "run-live" || id === "run-stopped") {
          stoppedIds.add(id);
          return { status: 200, body: stopped(id) };
        }
        return { status: 404, body: { code: "not_found", message: "No such backtest." } };
      }
      const report = /^\/api\/crew\/backtest\/([^/]+)\/report$/.exec(pathname);
      if (method === "GET" && report) {
        const id = decodeURIComponent(report[1] ?? "");
        if (stoppedIds.has(id)) return { status: 200, body: stopped(id) };
        if (scenario === "crew-backtest-running" && id === "run-live") return { status: 200, body: runningRun() };
        if (scenario === "crew-backtest-stopped" && id === "run-stopped") return { status: 200, body: stopped("run-stopped") };
        if (scenario === "crew-backtest-report" && id === "run-4n") return { status: 200, body: finished() };
        return { status: 404, body: { code: "not_found", message: "No such backtest." } };
      }
      return null;
    },
  };
}
