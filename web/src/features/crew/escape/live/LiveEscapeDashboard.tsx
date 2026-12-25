import { useState } from "react";
import type { Project } from "../../../../api/types";
import type { EscapeReport } from "../../../../generated/EscapeReport";
import { useRoute } from "../../../../product/state/route";
import { useNarrow } from "../../board/useWidth";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { asOf } from "./model";
import { CutNote, ChecksCard, EscapesCard, GapsCard, ReportCards, ReportTable, RevertsCard, WeeksCard } from "./DashboardParts";
import { LogTabs } from "./LogHead";
import { ProjectChip } from "./parts";
import { DEFAULT_WINDOW, engineLines, isLowSample, isWindow, laneLines, plainLines, WINDOWS, type Line } from "./report-model";
import { useEscapeReport, useEscapeThresholds } from "./useEscapes";
import "./escape-dashboard.css";

const SECTIONS = ["Merges and escapes by week", "Escapes", "Why it got through", "Checks from escapes", "Reverts", "By engine", "By area"] as const;

/** The window switch: only the three windows the report answers. Each press reads again; none is marked when no window is chosen. */
function WindowSwitch({ days, onPick }: { days: number | null; onPick(days: number): void }) {
  return (
    <span className="cx-cwseg" role="group" aria-label="Window">
      {WINDOWS.map((window) => (
        <button key={window} type="button" className={window === days ? "cx-on" : undefined} aria-pressed={window === days} onClick={() => onPick(window)}>
          {window} days
        </button>
      ))}
    </span>
  );
}

/** One list under its heading, with the way to the log and the line a cut list owes the reader. */
function ListSection({ title, first, lines, min, narrow, truncated, noun, had, more, logHref }: { title: string; first: string; lines: readonly Line[]; min: number; narrow: boolean; truncated: boolean; noun: string; had: "merges" | "escapes"; more?: string; logHref: string }) {
  return (
    <>
      <h5 className="cx-t10h5">
        {title}
        <a className="cx-t10r" href={logHref}>Open the escape log</a>
      </h5>
      {narrow ? <ReportCards lines={lines} min={min} /> : <ReportTable first={first} lines={lines} min={min} />}
      {truncated ? <CutNote shown={lines.length} noun={noun} had={had} more={more} /> : null}
    </>
  );
}

/** What stands where the figures would: a dash and why, never a zero for a figure that was not read. */
function Held({ why }: { why: string }) {
  return (
    <div className="cx-t10g cx-t10two cx-rpt-weeks">
      {["Escapes by week", "Escapes", "By engine and area"].map((label) => (
        <div key={label} className="cx-t10c">
          <span className="cx-t10l">{label}</span>
          <span className="cx-rpt-dash" aria-hidden="true">—</span>
          <span className="cx-t10f">{why}</span>
        </div>
      ))}
    </div>
  );
}

/** The report's place-holders while it is read: every section keeps its heading, and no figure of another window is kept. */
function Reading({ days }: { days: number | null }) {
  return (
    <div aria-busy="true">
      <span className="cx-t10f" role="status">{days === null ? "Reading the report" : `Reading the last ${days} days`}</span>
      <div className="cx-t10g cx-t10two cx-rpt-weeks">
        {SECTIONS.map((label) => (
          <div key={label} className="cx-t10c">
            <span className="cx-t10l">{label}</span>
            <span className="cx-rpt-sk cx-rpt-tall" />
          </div>
        ))}
      </div>
    </div>
  );
}

function Figures({ report, narrow, project }: { report: EscapeReport; narrow: boolean; project: string }) {
  const href = useCrewHref();
  const logHref = href({ page: "escapes", project });
  const low = isLowSample(report);
  const cut = report.by_area.truncated || report.by_engine.truncated;
  const hasModels = report.by_engine.rows.some((row) => row.model !== null);
  const engines = engineLines(report.by_engine);
  const anyUnmeasured = [...report.by_engine.rows, ...report.by_lane.rows].some((row) => row.merges === null);
  const tiles = narrow ? "cx-t10g cx-t10two" : "cx-t10g cx-rpt-tiles";
  return (
    <>
      <span className="cx-t10f">As of {asOf(report.as_of)} · weeks start on Monday (UTC)</span>
      {low ? (
        <div className="cx-fbx cx-amber" role="status">
          <p>Fewer than {report.min_merges} merges in the last {report.days} days ({report.merges}). The counts are real; a rate on this few merges mostly says luck, so no row shows one.</p>
        </div>
      ) : null}
      {narrow ? (
        <>
          <div className="cx-t10g cx-t10two">
            <EscapesCard report={report} low={low} cut={cut} />
            <RevertsCard report={report} />
          </div>
          <WeeksCard report={report} />
          <div className="cx-t10g cx-t10two">
            <GapsCard report={report} />
            <ChecksCard report={report} />
          </div>
        </>
      ) : (
        <>
          <div className="cx-t10g cx-t10two cx-rpt-weeks">
            <WeeksCard report={report} />
            <EscapesCard report={report} low={low} cut={cut} />
          </div>
          <div className={tiles}>
            <GapsCard report={report} />
            <ChecksCard report={report} />
            <RevertsCard report={report} />
          </div>
        </>
      )}
      <ListSection title={hasModels ? "By engine and model" : "By engine"} first={hasModels ? "Engine and model" : "Engine"} lines={engines} min={report.min_merges} narrow={narrow} truncated={report.by_engine.truncated} noun={hasModels ? "engine and model groups" : "engines"} had="merges" more={hasModels ? "More groups were left out." : undefined} logHref={logHref} />
      <ListSection title="By area" first="Area" lines={plainLines(report.by_area)} min={report.min_merges} narrow={narrow} truncated={report.by_area.truncated} noun="areas" had="merges" logHref={logHref} />
      {report.by_lane.rows.length > 0 ? (
        <ListSection title="By lane" first="Lane" lines={laneLines(report.by_lane)} min={report.min_merges} narrow={narrow} truncated={report.by_lane.truncated} noun="lanes" had="escapes" logHref={logHref} />
      ) : null}
      {anyUnmeasured ? (
        <div className="cx-fbx">
          <h6>Why merges and rate read Not measured</h6>
          <p>
            Merges record engine and area only, not model or lane, so rates are Not measured. Escapes without a model stay under engine; those without a lane appear under Unknown.
          </p>
        </div>
      ) : (
        <div className="cx-fbx">
          <h6>How the rate is counted</h6>
          <p>
            Rate is confirmed escapes over merges. Possible and dismissed escapes are left out. A row shows a rate from {report.min_merges} merges, the stored minimum, and says Not enough merges yet under it. A merge counts in each area it touched, so area merges add up to more than the window’s merges.
          </p>
        </div>
      )}
    </>
  );
}

const copy = (text: string) => {
  try {
    void navigator.clipboard?.writeText(text)?.catch(() => undefined);
  } catch {
    // A page with no clipboard leaves the error on screen to be read.
  }
};

/** The report of one window. Its own read, keyed by project and window, so a press of the switch drops the other window's figures at once. */
function Report({ project, days, narrow, onPick }: { project: string; days: number; narrow: boolean; onPick(days: number): void }) {
  const read = useEscapeReport(project, days);
  return <ReportBody read={read} project={project} days={days} narrow={narrow} onPick={onPick} />;
}

function ReportBody({ read, project, days, narrow, onPick }: { read: ReturnType<typeof useEscapeReport>; project: string; days: number; narrow: boolean; onPick(days: number): void }) {
  if (read.status === "loading") return <Reading days={days} />;
  if (read.status === "error") {
    const failure = read.error;
    const text = failure.code === "not_found" ? "This project is not on this device." : failure.code === "unreadable" ? "The escape log on this device can’t be read, so nothing is shown. Nothing was changed, and no escape was counted or removed." : failure.message;
    return (
      <>
        <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
          <Ic n="alert" sm />
          <span>
            <b>Can’t read the report.</b> {text}
          </span>
          <span className="cx-acts">
            <button type="button" className="cx-ghost" onClick={() => copy(`${failure.code}: ${failure.message}`)}>Copy the error</button>
            <button type="button" className="cx-btn" onClick={() => void read.reload()}>Try again</button>
          </span>
        </div>
        <Held why="Not shown while the report can’t be read" />
      </>
    );
  }
  const report = read.data;
  if (report.merges === 0) {
    const next = days === 30 ? 60 : days === 60 ? 90 : null;
    return (
      <div className="cx-cwstate">
        <b>No merges in the last {days} days</b>
        <p>
          Nothing reached the branch in this window, so there is nothing to count. When a merge lands it shows here by week, engine and area, and an escape against it counts from the week the merge landed.{next ? ` Try ${next} days for a longer look.` : ""}
        </p>
        {next ? <button type="button" className="cx-btn" onClick={() => onPick(next)}>Show {next} days</button> : null}
      </div>
    );
  }
  return <Figures report={report} narrow={narrow} project={project} />;
}

/**
 * Crew Designs v407, `escape-dashboard`: the escape report of one project on `GET /api/crew/escapes/report`, by week, engine
 * (with its models), area and lane. Display only: nothing here sends a write and no figure decides anything. Possible,
 * confirmed and dismissed are counted apart and never added into one escape count, a rate is confirmed over merges and only on
 * a row with merges, and the report has no project-wide rate, so none is drawn. A figure that was not read is a dash, never a
 * zero. The window is the log's stored window while that is one the report answers (30, 60 or 90); any other leaves the switch
 * unmarked and asks for a choice, since the service refuses it. A press of the switch reads again and the last press wins.
 */
export function LiveEscapeDashboard({ project, name, projects, onPick }: { project: string; name: string; projects: readonly Project[]; onPick(id: string): void }) {
  const route = useRoute();
  const inSettings = route.name === "settings";
  const [measure, narrow] = useNarrow();
  const thresholds = useEscapeThresholds();
  const [chosen, setChosen] = useState<number | null>(null);
  // The log's stored window is carried over; when it cannot be read, the report's own default stands.
  const carried = thresholds.status === "ready" ? thresholds.data.report_days : thresholds.status === "error" ? DEFAULT_WINDOW : null;
  const days = chosen ?? carried;
  return (
    <Frame live>
      <div className="cx-cwpg" ref={measure}>
        {!inSettings ? (
          <div className="cx-flcr">
            <span>Dashboard</span>
            <Ic n="right" sm />
            <b>Escape log</b>
          </div>
        ) : null}
        <div className="cx-t14pg">
          <div className="cx-t10hd">
            <b>Escape report</b>
            <span className="cx-rtag cx-lo">This device only</span>
            <span className="cx-t10sp">
              <ProjectChip name={name} projects={projects} current={project} onPick={onPick} />
              <WindowSwitch days={days !== null && isWindow(days) ? days : null} onPick={setChosen} />
            </span>
          </div>
          <LogTabs project={project} tab="report" />
          {days === null ? (
            <Reading days={null} />
          ) : !isWindow(days) ? (
            <>
              <div className="cx-cwbn cx-amber" style={{ margin: "0" }} role="status">
                <Ic n="info" sm />
                <span>
                  <b>No window chosen.</b> The Escape report shows 30, 60 or 90 days. This project’s log window is {days} days, which the report does not take. Pick one of the three.
                </span>
                <span className="cx-acts">
                  <button type="button" className="cx-btn" onClick={() => setChosen(DEFAULT_WINDOW)}>Show {DEFAULT_WINDOW} days</button>
                </span>
              </div>
              <Held why="Shown once a window is chosen" />
            </>
          ) : (
            <Report key={`${project}:${days}`} project={project} days={days} narrow={narrow} onPick={setChosen} />
          )}
        </div>
      </div>
    </Frame>
  );
}
