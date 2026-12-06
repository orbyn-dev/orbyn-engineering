import { vi } from "vitest";
import type { Project } from "../../../../api/types";
import type { BacktestEstimate } from "../../../../generated/BacktestEstimate";
import type { BacktestLaneInput } from "../../../../generated/BacktestLaneInput";
import type { BacktestLaneRun } from "../../../../generated/BacktestLaneRun";
import type { BacktestRun } from "../../../../generated/BacktestRun";
import type { BacktestSettings } from "../../../../generated/BacktestSettings";
import type { BacktestStartLane } from "../../../../generated/BacktestStartLane";
import type { BacktestStartRun } from "../../../../generated/BacktestStartRun";
import type { BacktestStartView } from "../../../../generated/BacktestStartView";

/** The project every backtest read names, as the mock's first project. */
export const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;

/** Sat 7 Nov 2026, 16:02 UTC: the day the design's sample run lives on. */
export const T = 1_793_923_200 + 16 * 3_600 + 2 * 60;

export const estimate = (over: Partial<BacktestEstimate> = {}): BacktestEstimate => ({
  project: "p-app",
  history_days: 180,
  outcome_days: 30,
  eligible_prs: 64,
  lanes: [],
  outcomes_measured: true,
  running: null,
  over_budget: [],
  ...over,
});

export const lane = (over: Partial<BacktestLaneRun> = {}): BacktestLaneRun => ({
  lane: "correctness",
  engine: "claude",
  model: "sonnet-5-5",
  kind: "review",
  state: "done",
  tokens_used: 1_280_000,
  outcome: "scored",
  findings_n: 21,
  unresolved_n: 2,
  score: { recall: { numerator: 6, denominator: 9, permille: 666 }, precision: { numerator: 6, denominator: 21, permille: 285 }, escapes_n: 9, findings_n: 21, unmatched_n: 15 },
  ...over,
});

/** A lane the escape log cannot score: finding counts only, never a zero rate. */
export const notMeasuredLane = (over: Partial<BacktestLaneRun> = {}): BacktestLaneRun =>
  lane({ lane: "security", engine: "opencode", model: "deepseek-v4", tokens_used: 396_000, outcome: "not_measured", findings_n: 9, unresolved_n: null, score: null, ...over });

export const run = (over: Partial<BacktestRun> = {}): BacktestRun => ({
  id: "run-4n",
  project: "p-app",
  state: "finished",
  budgets: [
    { engine: "claude", tokens: 1_500_000 },
    { engine: "codex", tokens: 1_000_000 },
    { engine: "opencode", tokens: 500_000 },
  ],
  stop_reason: null,
  created_unix: T,
  finished_unix: T + 29 * 60,
  lanes: [lane()],
  ...over,
});

export const startLane = (over: Partial<BacktestStartLane> = {}): BacktestStartLane => ({
  lane: "correctness",
  engine: "claude",
  model: "sonnet-5-5",
  kind: "review",
  ...over,
});

export const laneInput = (over: Partial<BacktestLaneInput> = {}): BacktestLaneInput => ({
  lane: "correctness",
  engine: "claude",
  model: "sonnet-5-5",
  kind: "review",
  ...over,
});

/** The run `start-view` reads back: the design's three review lanes and a budget for every engine. */
export const startRun = (over: Partial<BacktestStartRun> = {}): BacktestStartRun => ({
  id: "run-4n",
  state: "finished",
  lanes: [startLane(), startLane({ engine: "codex", model: "gpt-5-5" }), startLane({ lane: "security", engine: "opencode", model: "deepseek-v4" })],
  budgets: [
    { engine: "claude", tokens: 1_500_000 },
    { engine: "codex", tokens: 1_000_000 },
    { engine: "opencode", tokens: 500_000 },
  ],
  ...over,
});

export const backtestSettings = (over: Partial<BacktestSettings> = {}): BacktestSettings => ({
  project: "p-app",
  configured: true,
  history_days: 180,
  lanes: [
    { lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" },
    { lane: "correctness", engine: "codex", model: "gpt-5-5", kind: "review" },
    { lane: "security", engine: "opencode", model: "deepseek-v4", kind: "review" },
  ],
  budgets: [
    { engine: "claude", tokens: 1_500_000 },
    { engine: "codex", tokens: 1_000_000 },
    { engine: "opencode", tokens: 500_000 },
  ],
  ...over,
});

export const unsetSettings = (over: Partial<BacktestSettings> = {}): BacktestSettings => ({
  project: "p-app",
  configured: false,
  history_days: 180,
  lanes: [],
  budgets: [],
  ...over,
});

export const startView = (over: Partial<BacktestStartView> = {}): BacktestStartView => ({
  project: "p-app",
  run: startRun(),
  settings: backtestSettings(),
  ...over,
});

export type AnswerBody = { status: number; body?: unknown };
export type Answer = AnswerBody | "never" | Promise<AnswerBody>;

const json = async (answer: Answer): Promise<Response> => {
  const settled = await answer;
  if (settled === "never") return new Promise<Response>(() => undefined);
  return new Response(settled.body === undefined ? null : JSON.stringify(settled.body), { status: settled.status });
};

/** The calls the screens made, with the request init, so a test can say which write was sent. */
export type Call = { url: string; init?: RequestInit };

/** One fetch stub for the backtest screens: answer each route from `answers` and record every call. */
export function stubFetch(
  answers: {
    preview: Answer;
    projects: Answer;
    estimate?: Answer | ((url: string) => Answer);
    settings?: Answer;
    saveSettings?: Answer | ((body: unknown) => Answer);
    startView?: Answer;
    startViewById?: Record<string, Answer>;
    report?: Answer;
    reportById?: Record<string, Answer>;
    start?: Answer | ((body: unknown) => Answer);
    stop?: Answer;
  },
  calls: Call[],
) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? "GET").toUpperCase();
      calls.push({ url, init });
      if (url.startsWith("/api/projects")) return json(answers.projects);
      if (url.includes("/api/crew/preview")) return json(answers.preview);
      if (method === "GET" && url.includes("/api/crew/backtest/settings")) {
        return json(answers.settings ?? { status: 200, body: backtestSettings() });
      }
      if (method === "POST" && url.includes("/api/crew/backtest/settings")) {
        const parsed = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        const reply = typeof answers.saveSettings === "function" ? answers.saveSettings(parsed) : answers.saveSettings;
        return json(reply ?? { status: 200, body: backtestSettings() });
      }
      if (method === "POST" && url.includes("/api/crew/backtest/start")) {
        const parsed = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        const reply = typeof answers.start === "function" ? answers.start(parsed) : answers.start;
        return json(
          reply ?? {
            status: 422,
            body: { code: "unsupported", message: "A backtest cannot run yet: no replay engine is connected. The estimate and the report are available." },
          },
        );
      }
      if (method === "POST" && /\/api\/crew\/backtest\/[^/?]+\/stop/.test(url)) {
        return json(answers.stop ?? { status: 200, body: run({ state: "stopped", stop_reason: "stopped by the person" }) });
      }
      const view = /\/api\/crew\/backtest\/start-view\?project=([^&]+)/.exec(url);
      if (view) {
        const byProject = answers.startViewById?.[decodeURIComponent(view[1] ?? "")];
        return json(byProject ?? answers.startView ?? { status: 404, body: { code: "not_found", message: "No such route." } });
      }
      const report = /\/api\/crew\/backtest\/([^/?]+)\/report/.exec(url);
      if (report) {
        const byId = answers.reportById?.[decodeURIComponent(report[1] ?? "")];
        return json(byId ?? answers.report ?? { status: 404, body: { code: "not_found", message: "No such backtest." } });
      }
      if (url.includes("/api/crew/backtest/estimate")) {
        const reply = typeof answers.estimate === "function" ? answers.estimate(url) : answers.estimate;
        return json(reply ?? { status: 404, body: { code: "not_found", message: "No such route." } });
      }
      return json({ status: 404, body: { code: "not_found", message: "No such route." } });
    }),
  );
}

export const posts = (calls: readonly Call[]) => calls.filter(({ init }) => (init?.method ?? "GET") === "POST");
