import type { ReactNode } from "react";
import { routeHref, type CrewOrigin } from "../../../../product/state/route";
import { Loading } from "../../../../product/ui/states";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import type { AreaCoverageDetail } from "../../../../generated/AreaCoverageDetail";
import { isClickableCrewPath, openCrewPathInCode } from "../../runpage/link";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { count, dateOf, merges, NOT_MEASURED } from "./model";
import { useAreaCoverage } from "./useCapacity";
import "./capacity-live.css";

const FILE_TABLE = "minmax(0,1.9fr) minmax(0,1fr) minmax(0,.8fr) minmax(0,.9fr) minmax(0,1fr)";

export function CoverageErrorBanner({
  failure,
  message,
  onRetry,
  children,
}: {
  failure: ApiFailure;
  message: string;
  onRetry: () => void;
  children?: ReactNode;
}) {
  const detail = failure.code === NETWORK_ERROR ? failure.message : `${failure.code}: ${failure.message}`;
  const copy = () => {
    try {
      void navigator.clipboard?.writeText(detail).catch(() => undefined);
    } catch {
      /* no clipboard here: the text stays visible below */
    }
  };
  return (
    <>
      <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
        <Ic n="alert" sm />
        <span>{message}</span>
        <span className="cx-acts">
          <button type="button" className="cx-ghost" onClick={copy}>Copy the error</button>
          <button type="button" className="cx-btn" onClick={onRetry}>Try again</button>
        </span>
      </div>
      <small style={{ color: "var(--color-muted)" }}>{detail}</small>
      {children}
    </>
  );
}

function AreaFilesBody({ project, detail, projectName }: { project: string; detail: AreaCoverageDetail; projectName: string }) {
  const notInQueueTotal = Math.max(0, detail.agent_lines - detail.reviewed_lines - detail.in_queue_lines);
  if (detail.agent_lines === 0 || detail.files.length === 0) {
    return (
      <div className="cx-cwstate" style={{ margin: "48px auto 0" }}>
        <b>{`No agent-written lines are recorded for ${detail.area}`}</b>
        <p>
          {detail.not_measured_merges > 0
            ? `${merges(detail.not_measured_merges)} in ${detail.area} ${detail.not_measured_merges === 1 ? "is" : "are"} ${NOT_MEASURED}.`
            : `No measured merge in ${projectName} touched files in ${detail.area}.`}
        </p>
      </div>
    );
  }
  return (
    <>
      <span className="cx-t10f" style={{ margin: "0", color: "var(--color-muted)", fontSize: "11.5px" }}>
        {`${projectName} · ${count(detail.agent_lines)} agent-written lines from ${merges(detail.merges)}${detail.since_unix > 0 ? ` since ${dateOf(detail.since_unix)}` : ""}`}
      </span>
      {detail.not_measured_merges > 0 ? (
        <div className="cx-cwbn" style={{ margin: "0", flexWrap: "wrap" }}>
          <Ic n="info" sm />
          <span style={{ flex: 1, minWidth: "200px" }}>
            <b>{`${merges(detail.not_measured_merges)} in ${detail.area} ${detail.not_measured_merges === 1 ? "isn’t" : "aren’t"} in this breakdown.`}</b>
            {` Their lines are ${NOT_MEASURED}, not counted as read or unread.`}
          </span>
        </div>
      ) : null}
      {detail.truncated ? (
        <div className="cx-cwbn" style={{ margin: "0", flexWrap: "wrap" }} role="note">
          <Ic n="info" sm />
          <span>{`Showing the top ${detail.files.length} files by agent-written lines. Summary totals above cover every measured file in ${detail.area}.`}</span>
        </div>
      ) : null}
      <div className="cx-aptb cx-cov-table" style={{ gridTemplateColumns: FILE_TABLE }}>
        <div className="cx-h">File</div>
        <div className="cx-h">Agent-written lines</div>
        <div className="cx-h">Reviewed</div>
        <div className="cx-h">In your queue</div>
        <div className="cx-h">Not in a queue</div>
        {detail.files.flatMap((file) => [
          <div key={`${file.path}-0`}>
            {isClickableCrewPath(file.path) ? (
              <button
                type="button"
                className="cx-file-link"
                title={`Open ${file.path} in Code`}
                onClick={() => openCrewPathInCode(file.path, { projectId: project })}
              >
                <b>{file.path}</b>
              </button>
            ) : (
              <b>{file.path}</b>
            )}
            <small>{merges(file.merges)}</small>
          </div>,
          <div key={`${file.path}-1`}>
            <span className="cx-cov-narrow">Agent-written lines</span>
            <b>{count(file.agent_lines)}</b>
          </div>,
          <div key={`${file.path}-2`}>
            <span className="cx-cov-narrow">Reviewed</span>
            <b>{count(file.reviewed_lines)}</b>
          </div>,
          <div key={`${file.path}-3`}>
            <span className="cx-cov-narrow">In your queue</span>
            <b>{count(file.in_queue_lines)}</b>
          </div>,
          <div key={`${file.path}-4`}>
            <span className="cx-cov-narrow">Not in a queue</span>
            <b>{count(file.not_in_queue_lines)}</b>
          </div>,
        ])}
        <div>
          <b>{detail.area}</b>
          <small>{merges(detail.merges)}</small>
        </div>
        <div>
          <span className="cx-cov-narrow">Agent-written lines</span>
          <b>{count(detail.agent_lines)}</b>
        </div>
        <div>
          <span className="cx-cov-narrow">Reviewed</span>
          <b>{count(detail.reviewed_lines)}</b>
        </div>
        <div>
          <span className="cx-cov-narrow">In your queue</span>
          <b>{count(detail.in_queue_lines)}</b>
        </div>
        <div>
          <span className="cx-cov-narrow">Not in a queue</span>
          <b>{count(notInQueueTotal)}</b>
        </div>
      </div>
      <div className="cx-fbx">
        <h6>How to read this</h6>
        <p>
          Counts lines per merge hunk from provenance. Review is tracked per merge (Looks good or Commented), never per line; Not in a queue means unreviewed merges outside your queue.
        </p>
      </div>
    </>
  );
}

/** Read-only per-file coverage drill-down for one area (`GET /api/crew/capacity/coverage/area`). */
export function AreaCoverageView({
  project,
  projectName,
  area,
  from,
  onBack,
}: {
  project: string;
  projectName: string;
  area: string;
  from?: CrewOrigin;
  onBack: () => void;
}) {
  const href = useCrewHref();
  const read = useAreaCoverage(project, area);
  const coverageHref = href({ page: "coverage", project, ...(from ? { from } : {}) });
  return (
    <>
      <nav className="cx-flcr" aria-label="Breadcrumb" style={{ paddingLeft: 0, paddingRight: 0 }}>
        <a href={routeHref({ name: "crew", tab: "review", view: "dashboard", repo: project })} style={{ color: "var(--color-muted)" }}>
          Dashboard
        </a>
        <Ic n="right" sm />
        <a
          href={coverageHref}
          style={{ color: "var(--color-muted)" }}
          onClick={(event) => {
            event.preventDefault();
            onBack();
          }}
        >
          Review coverage
        </a>
        <Ic n="right" sm />
        <b>{area}</b>
      </nav>
      <div className="cx-t10hd">
        <b>{area}</b>
        <span className="cx-rtag cx-lo">This device only</span>
      </div>
      {read.status === "loading" ? <Loading label={`Reading files in ${area}`} rows={3} /> : null}
      {read.status === "error" ? (
        <CoverageErrorBanner
          failure={read.error}
          message="Couldn’t read the per-file coverage for this area. Nothing was changed, and no line was counted or removed."
          onRetry={() => void read.reload()}
        />
      ) : null}
      {read.status === "ready" ? <AreaFilesBody project={project} detail={read.data} projectName={projectName} /> : null}
    </>
  );
}
