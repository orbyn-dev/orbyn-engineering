/** Shared S4 stats grid (worker detail + selected-thread Session stats): recorded values, else Unknown. */
import { sessionStatsRows } from "./sessionProgress";
import type { SessionStatsView } from "./sessionProgressTypes";

export function SessionStatsGrid({ stats, ariaLabel, progressState }: {
  stats: SessionStatsView | null;
  ariaLabel: string;
  /** S10 hook on the worker detail: present when a persisted record exists, absent otherwise. */
  progressState?: "present" | "absent";
}) {
  const rows = sessionStatsRows(stats);
  const state = stats === null ? "absent" : stats.unknown ? "unknown" : stats.measured_zero ? "measured_zero" : "recorded";
  return (
    <div className="crew-sp-stats" role="group" aria-label={ariaLabel} data-session-stats-state={state} data-session-progress={progressState}>
      {rows.map((row) => (
        <div key={row.key} className={"crew-sp-stat" + (row.unknown ? " is-unknown" : "")} data-session-stat={row.key} data-unknown={row.unknown ? "true" : undefined}>
          <small>{row.label}</small>
          <b>{row.value}</b>
          {row.detail ? <small className="crew-sp-stat-detail">{row.detail}</small> : null}
        </div>
      ))}
    </div>
  );
}
