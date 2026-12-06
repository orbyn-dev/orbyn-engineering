// The reviewer backtest client (slice 4n + pass 505): the estimate, settings, start-view and report are Local reads,
// so a load, a refresh and a retry may all send them. Settings save, start and stop are Person-only writes and are only
// sent on a person's own click.
import { ApiFailure, request } from "../../../../api/client";
import type { BacktestEstimate } from "../../../../generated/BacktestEstimate";
import type { BacktestLaneInput } from "../../../../generated/BacktestLaneInput";
import type { BacktestRun } from "../../../../generated/BacktestRun";
import type { BacktestSettings } from "../../../../generated/BacktestSettings";
import type { BacktestStartInput } from "../../../../generated/BacktestStartInput";
import type { BacktestStartView } from "../../../../generated/BacktestStartView";
import type { UpdateBacktestSettingsBody } from "../../../../generated/UpdateBacktestSettingsBody";

/** The same shape the service's every crew id check accepts. */
const validRunId = (id: string): boolean => id.length <= 96 && /^[A-Za-z0-9:_-][A-Za-z0-9:_.-]*$/.test(id);

const query = (project: string) => `project=${encodeURIComponent(project)}`;
const path = (id: string): string => {
  if (!validRunId(id)) throw new ApiFailure("invalid", "That backtest’s id is not valid.", 0);
  return `/api/crew/backtest/${encodeURIComponent(id)}`;
};

export interface EstimateQuery {
  historyDays?: number;
  lanes?: readonly BacktestLaneInput[];
}

function estimateQuery(project: string, options?: EstimateQuery): string {
  const parts = [query(project)];
  if (options?.historyDays !== undefined) {
    parts.push(`history_days=${encodeURIComponent(String(options.historyDays))}`);
  }
  for (const lane of options?.lanes ?? []) {
    parts.push(`lane=${encodeURIComponent(lane.lane)}`);
    parts.push(`engine=${encodeURIComponent(lane.engine)}`);
    parts.push(`model=${encodeURIComponent(lane.model)}`);
    parts.push(`kind=${encodeURIComponent(lane.kind)}`);
  }
  return parts.join("&");
}

export const backtestApi = {
  /** How big a backtest would be: the merges it may replay, per-lane token estimates, and any per-engine budget overruns. */
  estimate: (project: string, optionsOrSignal?: EstimateQuery | AbortSignal, maybeSignal?: AbortSignal) => {
    const isSignal = optionsOrSignal instanceof AbortSignal;
    const options = isSignal ? undefined : optionsOrSignal;
    const signal = isSignal ? optionsOrSignal : maybeSignal;
    return request<BacktestEstimate>("GET", `/api/crew/backtest/estimate?${estimateQuery(project, options)}`, undefined, signal);
  },
  /** The project's saved opt-in backtest settings (`configured: false` when unset). Reads only. */
  settings: (project: string, signal?: AbortSignal) =>
    request<BacktestSettings>("GET", `/api/crew/backtest/settings?${query(project)}`, undefined, signal),
  /** Saves opt-in per-project backtest settings (`project_preferences`). Person-only write. */
  saveSettings: (body: UpdateBacktestSettingsBody) =>
    request<BacktestSettings>("POST", "/api/crew/backtest/settings", body),
  /** The input a start would need: saved opt-in settings and the most recent run's lanes and per-engine budgets. */
  startView: (project: string, signal?: AbortSignal) =>
    request<BacktestStartView>("GET", `/api/crew/backtest/start-view?${query(project)}`, undefined, signal),
  /** One run with each lane's state, findings, tokens and score (or why it has none). Reads only. */
  report: (id: string, signal?: AbortSignal) => request<BacktestRun>("GET", `${path(id)}/report`, undefined, signal),
  /** A person starts a backtest. Their own click sends it; refused with 422 while no live replay engine is attached. */
  start: (input: BacktestStartInput) => request<BacktestRun>("POST", "/api/crew/backtest/start", input),
  /** A person asks a running backtest to stop. Their own click sends it. */
  stop: (id: string) => request<BacktestRun>("POST", `${path(id)}/stop`),
};
