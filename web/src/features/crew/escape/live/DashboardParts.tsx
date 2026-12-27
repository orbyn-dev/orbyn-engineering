import { Fragment, useId, type ReactNode } from "react";
import type { EscapeReport } from "../../../../generated/EscapeReport";
import type { EscapeReportRow } from "../../../../generated/EscapeReportRow";
import { pluralWord } from "../../../../lib/format";
import { count, merges as mergesOf } from "./model";
import { barShares, rateCell, weekLabel, type Line } from "./report-model";

/** One tile: a label, a big figure with its unit, and what sits under it. */
export function Tile({ label, figure, unit, children, foot, className = "" }: { label: string; figure: string; unit?: string; children?: ReactNode; foot?: ReactNode; className?: string }) {
  return (
    <div className={`cx-t10c cx-rpt-card ${className}`.trim()}>
      <span className="cx-t10l">{label}</span>
      <span className="cx-t10b">
        {figure}
        {unit ? <small>{unit}</small> : null}
      </span>
      {children}
      {foot ? <span className="cx-t10f">{foot}</span> : null}
    </div>
  );
}

const Pair = ({ name, value }: { name: string; value: number }) => (
  <span>
    <i>{name}</i>
    <b>{count(value)}</b>
  </span>
);

/**
 * The weekly chart: a bar for every week the report sends, oldest first, empty weeks as zeros. A bar is the week's merges,
 * its bottom segment the confirmed escapes. Possible escapes are listed under the chart, never in the bar, and a dismissed one is
 * in no weekly column.
 */
export function WeeksCard({ report }: { report: EscapeReport }) {
  const busiest = Math.max(0, ...report.weeks.map((week) => week.merges));
  const noted = report.weeks.filter((week) => week.possible > 0 || week.confirmed > 0);
  const zeros = report.weeks.some((week) => week.merges === 0);
  const described = useId();
  return (
    <div className="cx-t10c cx-rpt-big cx-rpt-card">
      <span className="cx-t10l">Merges and escapes by week</span>
      <span id={described} hidden>
        {report.weeks.map((week) => `Week of ${weekLabel(week.week_start)}: ${mergesOf(week.merges)}, ${week.confirmed} confirmed, ${week.possible} possible.`).join(" ")}
      </span>
      <div className="cx-t10bars" role="img" aria-label="Merges and confirmed escapes per week" aria-describedby={described}>
        {report.weeks.map((week) => {
          const { bar, dark } = barShares(week.merges, week.confirmed, busiest);
          const label = weekLabel(week.week_start);
          return (
            <div key={week.week_start} title={`week of ${label}: ${mergesOf(week.merges)}, ${week.confirmed} confirmed, ${week.possible} possible`}>
              <i style={{ height: `${bar}%` }}>{dark > 0 ? <b style={{ height: `${dark}%` }} /> : null}</i>
              <em>{week.merges}</em>
              <em>{label}</em>
            </div>
          );
        })}
      </div>
      {noted.length > 0 ? (
        <div className="cx-t10e">
          {noted.map((week) => (
            <span key={week.week_start}>
              <i>Week of {weekLabel(week.week_start)}</i>
              <b>{[week.confirmed > 0 ? `${count(week.confirmed)} confirmed` : "", week.possible > 0 ? `${count(week.possible)} possible` : ""].filter(Boolean).join(" · ")}</b>
            </span>
          ))}
        </div>
      ) : null}
      <span className="cx-t10f">
        Bar height is the week’s merges; the bottom segment is its confirmed escapes. Possible escapes are listed here, not in the bar. A dismissed escape is in no weekly column.
        {zeros ? " Weeks with no merges are drawn as zeros, as the report sends them." : ""} {count(report.weeks.length)} {pluralWord(report.weeks.length, "week", "weeks")}, each starting on a UTC Monday.
      </span>
    </div>
  );
}

/** The escape totals of the window. The three states are counted apart, never added, and no project-wide rate is drawn: a rate sits on a row. */
export function EscapesCard({ report, low, cut }: { report: EscapeReport; low: boolean; cut: boolean }) {
  return (
    <Tile
      label="Escapes"
      figure={count(report.confirmed)}
      unit="confirmed"
      foot={
        low
          ? `of ${mergesOf(report.merges)} · last ${report.days} days · not enough merges yet for a rate`
          : cut
            ? `of ${mergesOf(report.merges)} · last ${report.days} days. These totals count every area, cut or not`
            : `of ${mergesOf(report.merges)} · last ${report.days} days. Rates are per engine and per area, below`
      }
    >
      <span className="cx-t10s">{count(report.possible)} possible · {count(report.dismissed)} dismissed, counted apart and never added</span>
    </Tile>
  );
}

/** Confirmed escapes by gap; a gap no one has set is Not set. */
export function GapsCard({ report }: { report: EscapeReport }) {
  const { test_gap, tooling_gap, unset } = report.gaps;
  return (
    <Tile label="Why it got through" figure={count(test_gap)} unit={pluralWord(test_gap, "test gap", "test gaps")} foot="Confirmed escapes only">
      <div className="cx-t10e">
        <Pair name="Tooling gap" value={tooling_gap} />
        <Pair name="Not set" value={unset} />
      </div>
    </Tile>
  );
}

/** Checks created from the window's escapes. A withdrawn check is in none of them. */
export function ChecksCard({ report }: { report: EscapeReport }) {
  const { added, being_written, failed } = report.checks;
  return (
    <Tile label="Checks from escapes" figure={count(added)} unit="added" foot="Over this window’s escapes. A withdrawn check is in none of these">
      <div className="cx-t10e">
        <Pair name="Being written" value={being_written} />
        <Pair name="Failed" value={failed} />
      </div>
    </Tile>
  );
}

/** Reverts are escapes of any state, also counted in their own state. The total they are of is the escapes in all three. */
export function RevertsCard({ report }: { report: EscapeReport }) {
  const all = report.possible + report.confirmed + report.dismissed;
  return (
    <Tile label="Reverts" figure={count(report.reverted)} unit={`of ${count(all)} ${pluralWord(all, "escape", "escapes")}`} foot="Also counted in their own state above">
      <span className="cx-t10s">came from a revert, in any state</span>
    </Tile>
  );
}

const Rate = ({ row, min }: { row: EscapeReportRow; min: number }) => {
  const cell = rateCell(row, min);
  if (cell.kind === "rate") return <b>{cell.text}</b>;
  if (cell.kind === "none") return <span className="cx-rpt-low">Not measured</span>;
  return (
    <span className="cx-rpt-low">
      Not enough merges yet<small>{cell.have} of the {cell.need} needed</small>
    </span>
  );
};

/** Merges where the report records them; Not measured where it does not (a model, a lane), never a zero. */
const Merges = ({ row }: { row: EscapeReportRow }) => (row.merges === null ? <span className="cx-rpt-low">Not measured</span> : <>{count(row.merges)}</>);

/** The note under a list the report cut: how many are shown, never an "of N", for the report does not say how many were left out. */
export function CutNote({ shown, noun, had, more }: { shown: number; noun: string; had: "merges" | "escapes"; more?: string }) {
  return (
    <p className="cx-t10f" role="note">
      Showing the {shown} busiest {noun}. {more ?? `More ${noun} had ${had}.`}
    </p>
  );
}

/** One grouped list as the design's table: engine, area or lane, then merges, confirmed, possible and dismissed apart, and the rate. */
export function ReportTable({ first, lines, min }: { first: string; lines: readonly Line[]; min: number }) {
  return (
    <div className="cx-aptb cx-rpt-tb">
      <div className="cx-h">{first}</div>
      <div className="cx-h">Merges</div>
      <div className="cx-h">Confirmed</div>
      <div className="cx-h">Possible · dismissed</div>
      <div className="cx-h">Rate</div>
      {lines.map(({ row, label, model }, index) => (
        <Fragment key={`${row.key}:${row.model ?? ""}:${index}`}>
          <div className={model ? "cx-rpt-model" : undefined}><b>{label}</b></div>
          <div><Merges row={row} /></div>
          <div>{count(row.confirmed)}</div>
          <div>{count(row.possible)} · {count(row.dismissed)}</div>
          <div><Rate row={row} min={min} /></div>
        </Fragment>
      ))}
    </div>
  );
}

/** The same facts as a card, for a narrow window: confirmed, possible and dismissed apart, then merges and the rate. */
export function ReportCards({ lines, min }: { lines: readonly Line[]; min: number }) {
  return (
    <>
      {lines.map(({ row, label }, index) => {
        const cell = rateCell(row, min);
        return (
          <div key={`${row.key}:${row.model ?? ""}:${index}`} className="cx-fbx">
            <b>{label}</b>
            <div className="cx-rpt-gap">
              <span>{count(row.confirmed)} confirmed</span>
              <span>{count(row.possible)} possible</span>
              <span>{count(row.dismissed)} dismissed</span>
            </div>
            <p>
              {row.merges === null ? "Merges: Not measured" : mergesOf(row.merges)} ·{" "}
              {cell.kind === "rate" ? `rate ${cell.text}` : cell.kind === "none" ? "Rate: Not measured" : `Not enough merges yet (${count(row.merges ?? 0)} of the ${cell.need} needed)`}
            </p>
          </div>
        );
      })}
    </>
  );
}
