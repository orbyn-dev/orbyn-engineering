import type { JSX } from "react";
import { LinkButton } from "../../../../ui/controls";
import { BotFace } from "../../bot-faces";
import { routeHref } from "../../../../product/state/route";
import { ACTIVITY_RUN_LEGEND_ENTRIES, ACTIVITY_RUN_LEGEND_GOAL, ACTIVITY_RUN_LEGEND_HEADING, ACTIVITY_RUN_LEGEND_LABEL, ACTIVITY_RUN_LEGEND_PARTIAL, ACTIVITY_RUN_LEGEND_PROJECTION } from "../../shared/continuityCopy";
import type { ActivityRunRow } from "./activityRunRowsModel";
import "./activityRunRows.css";

function RunRow({ row }: { row: ActivityRunRow }): JSX.Element {
  return (
    <article className="ch-run-row" role="listitem" data-run-row={row.kind} data-run-tone={row.tone}>
      <BotFace role="qa" phaseSeed={row.id} state={row.tone === "warn" ? "waiting" : "idle"} size={28} halo animated={false} />
      <div className="ch-run-main">
        <div className="ch-run-line">
          <strong>{row.title}</strong>
          <span className="ch-run-pill" data-tone={row.tone}>{row.pill}</span>
        </div>
        <p className="ch-run-meta">{row.meta}</p>
      </div>
      <LinkButton small tone="quiet" href={row.href}>Inspect</LinkButton>
    </article>
  );
}

/** Activity run rows: stale/unknown absent facts produce no row; E1/E2 legend link is a Pass 643 target. */
export function ActivityRunRows({ rows, projectId }: { rows: readonly ActivityRunRow[]; projectId: string }): JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <div className="ch-run-wrap">
      <div className="ch-run-list" role="list" aria-label="Run state">
        {rows.map((row) => <RunRow key={row.id} row={row} />)}
      </div>
      <div className="ch-run-foot">
        <a
          className="ch-run-legend-link"
          href={routeHref({ name: "crew", tab: "activity", repo: projectId })}
          onClick={(event) => {
            event.preventDefault();
            const target = document.getElementById("run-legend");
            target?.scrollIntoView?.({ block: "nearest" });
            target?.focus?.();
          }}
        >
          {ACTIVITY_RUN_LEGEND_LABEL}
        </a>
      </div>
      <section id="run-legend" className="ch-run-legend" tabIndex={-1} aria-label={ACTIVITY_RUN_LEGEND_HEADING} data-legend="partial">
        <h3>{ACTIVITY_RUN_LEGEND_HEADING}</h3>
        <p data-legend="partial"><b>Partial legend.</b> {ACTIVITY_RUN_LEGEND_PARTIAL}</p>
        <p>{ACTIVITY_RUN_LEGEND_GOAL}</p>
        <dl>
          {ACTIVITY_RUN_LEGEND_ENTRIES.map((entry) => (
            <div key={entry.label}><dt>{entry.label}</dt><dd>{entry.note}</dd></div>
          ))}
        </dl>
        <p data-projection="policy-turn-budget-stop-label">{ACTIVITY_RUN_LEGEND_PROJECTION}</p>
      </section>
    </div>
  );
}

/** Return Briefing run-state block; ledger data and Run proof stay separate. */
export function ReturnBriefingRunRows({ rows }: { rows: readonly ActivityRunRow[] }): JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <div className="cng-card cng-card-surface ch-run-card" role="group" aria-label="Run state">
      <div className="cng-line">
        <h3 className="cng-title">Run state</h3>
      </div>
      <div className="ch-run-list" role="list" aria-label="Run state rows">
        {rows.map((row) => <RunRow key={row.id} row={row} />)}
      </div>
    </div>
  );
}
