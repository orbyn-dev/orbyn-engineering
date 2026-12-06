import { useState } from "react";
import type { Project } from "../../../../api/types";
import type { OracleRun } from "../../../../generated/OracleRun";
import { navigate } from "../../../../product/state/route";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { useNarrow } from "../../board/useWidth";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { useOracleReport } from "./useOracle";

function statusClass(status: OracleRun["status"]): string {
  if (status === "passed") return "cx-st cx-ok";
  if (status === "failed" || status === "stopped") return "cx-st cx-err";
  if (status === "running") return "cx-st cx-info";
  return "cx-st";
}

function statusLabel(run: OracleRun): string {
  switch (run.status) {
    case "passed":
      return run.survived > 0 ? `Passed · ${run.survived} survived` : "Gate passed";
    case "failed":
      return "Gate failed";
    case "not_installed":
      return "Oracle tool not installed";
    case "not_measured":
      return "Not measured";
    case "stopped":
      return "Stopped";
    case "running":
      return "Running";
    case "skipped":
      return "Skipped";
  }
}

function RunCard({ run }: { run: OracleRun }) {
  return (
    <div className="cx-fbx" style={{ gap: "8px" }}>
      <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
        <b style={{ color: "var(--color-text)", fontSize: "13px" }}>{`Task ${run.task_id}`}</b>
        <span className={statusClass(run.status)}>
          <i className="cx-sd" />
          {statusLabel(run)}
        </span>
        {run.blocks_merge ? <span className="cx-apchip">Blocks merge</span> : null}
        <span style={{ marginLeft: "auto", color: "var(--color-muted)", fontSize: "12px" }}>
          {run.tool_name ?? run.author_engine ?? run.runner_kind}
          {run.made > 0 ? ` · ${run.killed} of ${run.made} killed` : ""}
        </span>
      </div>
      <p>{run.summary}</p>
      {run.setup_hint ? <small style={{ color: "var(--color-muted)" }}>{run.setup_hint}</small> : null}
      {run.survivors.length > 0 ? (
        <div className="cx-aptb" style={{ gridTemplateColumns: "64px minmax(0,1.2fr) minmax(0,1.6fr)" }}>
          <div className="cx-h">Mutant</div>
          <div className="cx-h">Where</div>
          <div className="cx-h">What was changed</div>
          {run.survivors.flatMap((s) => [
            <div key={`${s.id}-id`}><b>{s.id}</b></div>,
            <div key={`${s.id}-loc`}>{`${s.file}:${s.line}`}</div>,
            <div key={`${s.id}-chg`}><span className="cx-t14code" style={{ padding: "2px 6px", display: "inline-block" }}>{s.change}</span></div>,
          ])}
        </div>
      ) : null}
    </div>
  );
}

/**
 * Live Oracle report page (`#/settings/crew/oracle/report`), showing surviving mutants, failures,
 * and neutral `"Oracle tool not installed"` notices from `GET /api/crew/oracle/report`.
 */
export function LiveOracleReport({
  project,
  name,
  projects,
  onPick,
}: {
  project: string;
  name: string;
  projects: readonly Project[];
  onPick(id: string): void;
}) {
  const [days, setDays] = useState<30 | 60 | 90>(60);
  const read = useOracleReport(project, days);
  const [ref, narrow] = useNarrow();
  const href = useCrewHref();
  const report = read.data;

  return (
    <Frame sheet live>
      <div ref={ref} className={`cx-cwsheet${narrow ? " cx-narrow" : ""}`} style={{ maxWidth: "760px" }}>
        <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
          <a
            className="cx-ghost cx-sm"
            href={href({ page: "oracle", project })}
            onClick={(event) => {
              event.preventDefault();
              navigate({ name: "settings", section: "crew", crewPage: "oracle", repo: project });
            }}
          >
            <Ic n="left" sm />
            Oracle settings
          </a>
          <h3 style={{ margin: "0", fontSize: "16px", fontWeight: 500, color: "var(--color-text)" }}>
            Crew › Independent oracle › Report
            <span className="cx-cwpv">Preview</span>
          </h3>
          <span style={{ marginLeft: "auto", display: "flex", gap: "8px", alignItems: "center", flexWrap: "wrap" }}>
            {projects.length > 1 ? (
              <select
                aria-label="Project"
                className="cx-sv"
                value={project}
                onChange={(event) => onPick(event.target.value)}
              >
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            ) : (
              <span className="cx-t10sel">
                <Ic n="folder" sm />
                {name}
              </span>
            )}
            <div className="cx-cwseg" role="group" aria-label="Report window">
              {([30, 60, 90] as const).map((d) => (
                <button
                  key={d}
                  type="button"
                  className={days === d ? "cx-ghost cx-sm cx-on" : "cx-ghost cx-sm"}
                  aria-pressed={days === d}
                  onClick={() => setDays(d)}
                >
                  {`${d} days`}
                </button>
              ))}
            </div>
          </span>
        </div>

        {read.status === "loading" ? <Loading label="Reading independent oracle report" rows={3} /> : null}
        {read.status === "error" ? (
          <ErrorState title="Can’t read oracle report" failure={read.error} onRetry={() => void read.reload()} />
        ) : null}

        {report && read.status === "ready" ? (
          <>
            <div className="cx-t10g cx-t10two" style={{ gridTemplateColumns: "minmax(0,1fr) minmax(0,1fr)" }}>
              <div className="cx-t10c">
                <span className="cx-t10l">Oracle runs</span>
                <span className="cx-t10b">{`${report.total_runs} in ${report.window_days} days`}</span>
                <span className="cx-t10s">{`${report.independent_runs} independent · ${report.passed} passed · ${report.failed} failed`}</span>
                <span className="cx-t10f">{report.enabled ? (report.gate_enabled ? "Gating on Full or On" : "Report only") : "Off for this project"}</span>
              </div>
              <div className="cx-t10c">
                <span className="cx-t10l">Tool status</span>
                <span className="cx-t10b">{`${report.not_installed} not installed · ${report.not_measured} not measured`}</span>
                <span className="cx-t10s">{`${report.stopped} stopped`}</span>
              </div>
            </div>

            {report.recent.length === 0 ? (
              <Empty title={`No independent oracle runs in the last ${report.window_days} days`}>
                <p>
                  {report.enabled
                    ? "Runs appear here automatically after a code task passes its author checks."
                    : "Turn on Independent oracle in settings to verify tasks after author checks pass."}
                </p>
              </Empty>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
                {report.recent.map((run) => (
                  <RunCard key={run.id} run={run} />
                ))}
              </div>
            )}
          </>
        ) : null}
      </div>
    </Frame>
  );
}
