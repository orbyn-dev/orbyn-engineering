import { useAsync } from "../../../../lib/useAsync";
import type { BacktestRun } from "../../../../generated/BacktestRun";
import { backtestApi, type EstimateQuery } from "./api";

/** One project's backtest estimate. A read, never a write; a retry or parameter change reads again. */
export const useBacktestEstimate = (project: string, options?: EstimateQuery) => {
  const days = options?.historyDays ?? "saved";
  const lanesKey = options?.lanes?.map((l) => `${l.lane}:${l.engine}:${l.model}:${l.kind}`).join(",") ?? "saved";
  return useAsync(`crew-backtest-estimate:${project}:${days}:${lanesKey}`, (signal) =>
    backtestApi.estimate(project, options, signal),
  );
};

/** One project's start input: saved opt-in settings plus the most recent run's lanes and per-engine budgets. */
export const useBacktestStartView = (project: string) =>
  useAsync(`crew-backtest-start-view:${project}`, (signal) => backtestApi.startView(project, signal));

/** One backtest run; null when the frame names none, which reads nothing. A read, never a write. */
export const useBacktestReport = (id: string) =>
  useAsync<BacktestRun | null>(`crew-backtest:${id}`, (signal) => (id ? backtestApi.report(id, signal) : Promise.resolve(null)));
