import { StatusPill } from "../../../ui/native";
import { paceCopy, paceShortLabel, resetText, type FamilyPool } from "./usageLimitsModel";

interface PooledLimitsSectionProps {
  pool: FamilyPool;
  now?: number;
}

/** Renders the aggregated multi-account pool summary for one engine family. */
export function PooledLimitsSection({ pool, now = Date.now() }: PooledLimitsSectionProps) {
  return (
    <section className="limit-group limit-pool" aria-label={`${pool.familyName} pool`}>
      <div className="limit-group-head">
        <h2>{pool.familyName}</h2>
        <StatusPill tone="idle" label={`Pooled across ${pool.accountCount} accounts`} />
      </div>
      {pool.windows.map((win) => {
        const nextReset = win.resets[0] ?? null;
        const nextResetText = nextReset ? resetText(nextReset.resetsAt, now) : null;
        const tooltip =
          win.pace !== null && win.paceRemainingPercent !== null
            ? `${win.usedPercent}% used · ${win.paceRemainingPercent}% of window left\n${paceCopy(win.pace)}`
            : `${win.usedPercent}% used · ${win.remainingPercent}% left`;
        return (
          <div className="limit-win limit-pool-win" key={win.key} role="group" aria-label={`${win.label} pooled`}>
            <div>
              <b>{win.label}</b>
              {nextReset ? (
                <small>
                  Next restore +{nextReset.restoresPercent}% · {nextReset.engineName}
                  {nextResetText ? ` (${nextResetText.sub.replace(/^Resets\s+/i, "resets ")})` : ""}
                </small>
              ) : (
                <small>{win.remainingPercent}% remaining</small>
              )}
            </div>
            <div className="limit-used" title={tooltip}>
              <div className="limit-bar-stack">
                <div
                  className="limit-pool-segbar"
                  role="meter"
                  aria-label={`${win.label} pooled`}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={win.usedPercent}
                  aria-valuetext={`${win.usedPercent}% used across ${pool.accountCount} accounts`}
                >
                  {win.accounts.map((account, index) => (
                    <span
                      key={`${win.key}:${account.engineId}`}
                      className="limit-pool-seg"
                      data-index={index + 1}
                      data-suppressed={account.suppressedByWeekly || undefined}
                      title={`${account.engineName}: ${account.usedPercent}% used`}
                    >
                      <i style={{ width: `${account.usedPercent}%` }} />
                    </span>
                  ))}
                </div>
                <div className="limit-pool-legend">
                  {win.accounts.map((account, index) => (
                    <span key={`${win.key}:${account.engineId}`} className="limit-pool-legend-item">
                      <b>{index + 1}</b> {account.engineName} · {account.usedPercent}%
                    </span>
                  ))}
                </div>
              </div>
              <span className="limit-pct">{win.usedPercent}% used</span>
            </div>
            <span className="limit-end">
              {win.pace ? (
                <span className="limit-pace-tag" data-pace={win.pace}>
                  {paceShortLabel(win.pace)}
                </span>
              ) : null}
              {nextResetText?.at && nextResetText.at !== nextResetText.sub ? (
                <span className="limit-at">{nextResetText.at}</span>
              ) : null}
            </span>
          </div>
        );
      })}
    </section>
  );
}
