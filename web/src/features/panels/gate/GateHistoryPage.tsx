import { AlertTriangle } from "lucide-react";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import "../../../styles/panelStrip.css";
import "../../../styles/pages.css";
import { useEffect, useState } from "react";
import { navigate } from "../../../product/state/route";
import { copyText } from "../../../product/ui/copyText";
import { Empty, ErrorState, Loading, NarrowBack } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { tabKeys } from "../../../ui/tabKeys";
import { useGateHistory } from "./gateClient";
import type { GateHistoryOutcome } from "./gateTypes";
import "./gate.css";

const OUTCOME_LABEL: Record<GateHistoryOutcome, string> = {
  passed: "Passed",
  blocked: "Blocked",
  overridden: "Overridden",
  error: "Couldn’t run",
};

/** Review gate run history (`t-gate-log`), homed inside Reviews (`#/pulls?tab=gate`). */
export function GateHistoryPage({ embeddedInReviews = false }: { embeddedInReviews?: boolean }) {
  const { history, loading, error, reload } = useGateHistory();
  const [openLogs, setOpenLogs] = useState<Set<string>>(() => new Set());

  useEffect(() => {
    setOpenLogs(new Set());
  }, [history]);

  const toggleLog = (id: string) => {
    setOpenLogs((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const isEmpty = !history || (history.entries.length === 0 && !history.errorNotice);

  return (
    <section className="page gate-hist-page" aria-label="Review gate">
      <header className="gate-hist-head">
        <div className="gate-hist-title">
          <NarrowBack to={embeddedInReviews ? { name: "pulls" } : undefined} />
          <h1 tabIndex={-1} data-page-title>
            Review gate
          </h1>
          {history?.periodLabel ? <span className="gate-hist-period">{history.periodLabel}</span> : null}
        </div>
        {embeddedInReviews ? (
          <div
            className="gate-hist-tabs"
            role="tablist"
            aria-label="Reviews sections"
            onKeyDown={(event) => tabKeys(event, (index) => { if (index === 0) navigate({ name: "pulls" }); })}
          >
            <button
              type="button"
              role="tab"
              aria-selected={false}
              tabIndex={-1}
              className="btn btn-quiet btn-small"
              onClick={() => navigate({ name: "pulls" })}
            >
              Pull requests
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={true}
              tabIndex={0}
              className="btn btn-secondary btn-small"
            >
              Review gate
            </button>
          </div>
        ) : null}
      </header>

      {loading && !history ? (
        <Loading label="Loading review gate history" rows={4} />
      ) : error ? (
        <ErrorState title="Couldn’t load review gate history" failure={error} onRetry={reload} />
      ) : isEmpty ? (
        <Empty title="No review gate runs">
          <Button small tone="primary" onClick={() => navigate({ name: "pulls" })}>
            Open Reviews
          </Button>
        </Empty>
      ) : (
        <>
          {history.errorNotice ? (
            <div className="gate-hist-banner" role="alert">
              <AlertTriangle size={15} aria-hidden />
              <span className="gate-hist-banner-msg">{history.errorNotice.message}</span>
              {history.errorNotice.canOpenProviders !== false ? (
                <Button small tone="primary" onClick={() => navigate({ name: "settings", section: "providers" })}>
                  Open Providers
                </Button>
              ) : null}
            </div>
          ) : null}

          <div className="gate-hist-stats" aria-label="Review gate summary">
            <div className="gate-hist-stat">
              <span className="gate-hist-stat-label">Reviews</span>
              <strong className="gate-hist-stat-value">{history.counts.reviews}</strong>
            </div>
            <div className="gate-hist-stat">
              <span className="gate-hist-stat-label">Passed</span>
              <strong className="gate-hist-stat-value">{history.counts.passed}</strong>
            </div>
            <div className="gate-hist-stat">
              <span className="gate-hist-stat-label">Blocked</span>
              <strong className="gate-hist-stat-value">{history.counts.blocked}</strong>
            </div>
            <div className="gate-hist-stat">
              <span className="gate-hist-stat-label">Overridden</span>
              <strong className="gate-hist-stat-value">{history.counts.overridden}</strong>
            </div>
          </div>

          {history.entries.length > 0 ? (
            <div className="gate-hist-table" role="table" aria-label="Review gate history">
              <div className="gate-hist-row gate-hist-row-head" role="row">
                <span role="columnheader">Run</span>
                <span role="columnheader">Branch</span>
                <span role="columnheader">When</span>
                <span role="columnheader">Outcome</span>
                <span role="columnheader" className="gate-hist-cell gate-hist-actions">
                  <span className="sr-only">Log</span>
                </span>
              </div>
              {history.entries.map((entry) => {
                const hasLog = entry.log !== undefined;
                const logOpen = hasLog && openLogs.has(entry.id);
                return (
                  <div key={entry.id} className="gate-hist-row" role="row">
                    <div className="gate-hist-cell gate-hist-run" role="cell">
                      {entry.threadId ? (
                        <button
                          type="button"
                          className="gate-hist-thread-link"
                          onClick={() => navigate({ name: "thread", id: entry.threadId! })}
                        >
                          {entry.title}
                        </button>
                      ) : (
                        <span className="gate-hist-entry-title">{entry.title}</span>
                      )}
                      {entry.exitCode !== null && entry.exitCode !== undefined ? (
                        <span className="gate-exit">exit code {entry.exitCode}</span>
                      ) : null}
                    </div>
                    <div className="gate-hist-cell" role="cell">
                      <span className="gate-hist-branch">{entry.branch || "—"}</span>
                    </div>
                    <div className="gate-hist-cell" role="cell">
                      <span className="gate-hist-when">{entry.whenLabel}</span>
                    </div>
                    <div className="gate-hist-cell" role="cell">
                      <span className="gate-hist-pill" data-outcome={entry.outcome}>
                        {OUTCOME_LABEL[entry.outcome]}
                      </span>
                    </div>
                    <div className="gate-hist-cell gate-hist-actions" role="cell">
                      {hasLog ? (
                        <Button
                          small
                          tone="quiet"
                          aria-expanded={logOpen}
                          aria-label={`${logOpen ? "Hide log" : "View log"}: ${entry.title}`}
                          onClick={() => toggleLog(entry.id)}
                        >
                          {logOpen ? "Hide log" : "View log"}
                        </Button>
                      ) : null}
                    </div>
                    {logOpen ? (
                      <div className="gate-hist-log-panel" role="cell" aria-colspan={5}>
                        <div className="gate-hist-log-bar">
                          <Button small tone="quiet" onClick={() => void copyText(entry.log!, "Log copied")}>
                            Copy log
                          </Button>
                        </div>
                        <pre className="gate-log" tabIndex={0} aria-label={`${entry.title} log`}>
                          {entry.log}
                        </pre>
                      </div>
                    ) : null}
                  </div>
                );
              })}
            </div>
          ) : (
            <Empty title="No review gate runs">
              <Button small tone="primary" onClick={() => navigate({ name: "pulls" })}>
                Open Reviews
              </Button>
            </Empty>
          )}
        </>
      )}
    </section>
  );
}
