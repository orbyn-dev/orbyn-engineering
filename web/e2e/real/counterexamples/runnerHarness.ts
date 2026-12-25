import { expect } from "@playwright/test";
import { resolve } from "node:path";
import { startProject, type Service } from "../service";

const WEB = resolve(import.meta.dirname, "../../..");
const RUNNER = resolve(WEB, "e2e/counterexamples/runner/runner.mjs");

export interface CounterexampleScenarioAnswer {
  id: string;
  digest: string;
  version: number;
}

export interface CounterexampleRunReport {
  confidence: string;
  schedulesPlanned: number;
  schedulesRun: number;
  elapsedMs?: number;
  reduced?: unknown;
  results: {
    outcome: string;
    label: string;
    replyOrder: string[];
    samples: number;
    completed: boolean;
    durationMs?: number;
  }[];
}

export interface CounterexampleRunAnswer {
  id: string;
  status: string;
  error?: string;
  report?: CounterexampleRunReport;
}

export function startCounterexamplesRunner() {
  return startProject({
    forge: true,
    env: {
      ORBYN_COUNTEREXAMPLES_RUNNER: JSON.stringify({
        program: process.execPath,
        args: [RUNNER],
        cwd: WEB,
      }),
    },
  });
}

export async function waitForCounterexampleRun(
  service: Service,
  projectId: string,
  started: CounterexampleRunAnswer,
  options: { timeoutMs?: number; pollMs?: number } = {},
): Promise<CounterexampleRunAnswer> {
  let run = started;
  const deadline = Date.now() + (options.timeoutMs ?? 180_000);
  const pollMs = options.pollMs ?? 1000;
  while (Date.now() < deadline) {
    run = await service.api<CounterexampleRunAnswer>(
      "GET",
      `/api/crew/projects/${projectId}/counterexamples/runs/${started.id}`,
    );
    if (run.status !== "running" && run.status !== "proposed") break;
    await new Promise((done) => setTimeout(done, pollMs));
  }
  return run;
}

export function expectRepeatablePass(
  run: CounterexampleRunAnswer,
  options: { minSchedules?: number; maxSchedules?: number; snippetLimit?: number; checkSamples?: boolean } = {},
): CounterexampleRunReport {
  expect(run.status, JSON.stringify(run).slice(0, options.snippetLimit ?? 1600)).toBe("passed");
  const report = run.report;
  expect(report).toBeDefined();
  if (!report) throw new Error("Expected counterexample run report");
  expect(report.confidence).toBe("repeatable");
  if (options.minSchedules !== undefined) expect(report.schedulesPlanned).toBeGreaterThanOrEqual(options.minSchedules);
  if (options.maxSchedules !== undefined) expect(report.schedulesPlanned).toBeLessThanOrEqual(options.maxSchedules);
  expect(report.schedulesRun).toBe(report.schedulesPlanned);
  expect(report.results.every((result) => result.outcome === "pass")).toBe(true);
  expect(report.results.every((result) => result.completed)).toBe(true);
  if (options.checkSamples !== false) expect(report.results.every((result) => result.samples > 0)).toBe(true);
  return report;
}
