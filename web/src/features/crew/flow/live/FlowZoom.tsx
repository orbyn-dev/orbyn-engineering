import { useEffect, useState } from "react";
import { ApiFailure } from "../../../../api/client";
import type { FlowFinding } from "../../../../generated/FlowFinding";
import type { FlowLane } from "../../../../generated/FlowLane";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import { ErrorState, Empty, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { DownIcon, RightIcon, StageIcon } from "./glyphs";
import { cellOf, decidedBy, resumedNote, wasResumed, laneWord, plain, roundView, shortCommit, STAGES, stageWord, taskFinal, when } from "./model";
import { checkWord, findingStatusWord, laneFacts } from "../../map/model";
import { useTaskWrite, WriteStatus } from "../../writes/TaskWrite";
import { useFlowTask, useRefresh } from "./useFlow";
import { ReviewConsent, consentKey } from "./ReviewConsent";
import { LaneRule } from "./LaneRule";
import { RequiredLanes } from "./RemoveLane";
import { flowApi } from "./api";
import { RunPage } from "../../runpage/RunPage";
import { FindingDismissalNote, RouteRejected } from "./FindingExtras";
import { LaneDetail } from "./LaneDetail";
import { TaskArtifacts } from "./TaskArtifacts";
import { TaskGates } from "./TaskGates";
import { RestartHistory } from "./RestartHistory";
import { RouteChoose } from "./RouteChoose";

/** The Review queue is not a tab of the Crew view yet, so Review has nowhere to open. */
const NO_QUEUE = "The Review queue is not in this app yet";

/**
 * One task zoomed, on the Flow task route: the ten stages as a list with the reviewer lanes under their stage, then the
 * brief, the route, the findings, the gates, the rounds, the merge, main and the person's part. No check, command, output
 * or "proves" text is in the answer, so none is drawn. A gate's reason is present only once the task is final.
 */
export function FlowZoom({ id, onBack, onCrew }: { id: string; onBack(): void; onCrew?(crew: string): void }) {
  const read = useFlowTask(id);
  useEffect(() => {
    if (read.data?.row.id === id && read.data.crew) onCrew?.(read.data.crew);
  }, [id, read.data, onCrew]);
  const running = read.data ? !["passed", "stopped", "cancelled"].includes(read.data.row.state) : false;
  const reviewing = (read.data?.review_consents?.length ?? 0) > 0
    || read.data?.lanes.some((lane) => !["passed", "stopped", "cancelled"].includes(lane.state));
  useRefresh(read.refreshQuietly, !running && !reviewing);
  const back = (
    <Button small onClick={onBack}>
      All tasks
    </Button>
  );
  if (read.status === "loading") return <Loading label="Reading the task" rows={4} />;
  if (read.status === "error" && !read.data) {
    const missing = read.error instanceof ApiFailure && read.error.status === 404;
    return (
      <div className="fv-body">
        <div className="fv-crumb">{back}</div>
        {missing ? <Empty title="This task isn’t in Flow" /> : <ErrorState title="Can’t read this task" failure={read.error} onRetry={() => void read.reload()} />}
      </div>
    );
  }
  return <Detail key={id} detail={read.data!} back={back} onChanged={async () => { const fresh = await flowApi.task(id); if (fresh.row.id !== id) throw new Error("Wrong task"); read.setData(fresh); }} />;
}

function Detail({ detail, back, onChanged }: { detail: FlowTaskDetail; back: React.ReactNode; onChanged(): Promise<void> | void }) {
  const { row } = detail;
  const round = roundView(row);
  const final = taskFinal(row.state);
  // The zoom has no card flags: Cancel is for a task that has not ended, and Re-run checks for one that passed (the board's card also
  // offers it for some stopped tasks). The service decides and refuses the rest.
  const write = useTaskWrite({ id: row.id, name: row.name, allowCancel: !final, allowRerun: row.state === "passed", onDone: onChanged });
  const cancel = write.can("cancel");
  const rerun = write.can("rerun");
  // The Run page, the artifacts view, the gates view and the lane view are this task's records as screens of their own:
  // the Run page, artifacts view and lane view read their own routes, and the gates view reads this task's detail. None of them writes.
  const [view, setView] = useState<
    | { kind: "task" }
    | { kind: "run" }
    | { kind: "artifacts" }
    | { kind: "gates" }
    | { kind: "lane"; lane: string }
  >({ kind: "task" });
  if (view.kind === "run") {
    return (
      <div className="fv-body fv-zoom">
        <RunPage detail={detail} onBack={() => setView({ kind: "task" })} />
      </div>
    );
  }
  if (view.kind === "artifacts") {
    return <TaskArtifacts id={row.id} name={row.name || "Untitled task"} onBack={() => setView({ kind: "task" })} />;
  }
  if (view.kind === "gates") {
    return <TaskGates id={row.id} name={row.name || "Untitled task"} onBack={() => setView({ kind: "task" })} />;
  }
  if (view.kind === "lane") {
    return (
      <LaneDetail
        id={row.id}
        lane={view.lane}
        name={row.name || "Untitled task"}
        onBack={() => setView({ kind: "task" })}
        onChanged={onChanged}
      />
    );
  }
  return (
    <div className="fv-body fv-zoom">
      <div className="fv-crumb">
        {back}
        <h2 tabIndex={-1} data-page-title>{row.name || "Untitled task"}</h2>
        <span className="fv-badge">{round.text}</span>
        <span className="fv-badge">{plain(row.state)}</span>
        <span className="fv-spacer" />
        <button type="button" className="fv-off" onClick={() => setView({ kind: "artifacts" })}>
          Artifacts
        </button>
        <button type="button" className="fv-off" onClick={() => setView({ kind: "gates" })}>
          Gates
        </button>
        <button type="button" className="fv-off" onClick={() => setView({ kind: "run" })}>
          Run page
        </button>
        <button type="button" className="fv-off" disabled={!cancel.enabled} title={cancel.why ?? undefined} onClick={() => write.ask("cancel")}>
          Cancel
        </button>
        <button type="button" className="fv-off" disabled={!rerun.enabled} title={rerun.why ?? undefined} onClick={() => write.ask("rerun")}>
          Re-run checks
        </button>
      </div>
      <WriteStatus id={row.id} op={write.op} />
      {write.dialog}
      {wasResumed(row) ? (
        <p className="fv-note" role="note">
          {resumedNote(row)}
        </p>
      ) : null}
      {detail.truncated ? (
        <p className="fv-note" role="note">
          A list of this task was cut at its cap; the newest are shown.
        </p>
      ) : null}

      <div className="fv-stages" role="list" aria-label="Stages">
        {STAGES.map((one) => {
          const cell = cellOf(row, one.stage);
          const word = stageWord(one.stage, cell);
          const lanes = detail.lanes.filter((lane) => (one.stage === "code" ? lane.group === "code" : one.stage === "security" ? lane.group === "security" : false));
          const consents = (detail.review_consents ?? []).filter((c) => c.task === row.id
            && (one.stage === "security" ? c.lane === "security" : one.stage === "code" && c.lane !== "security"));
          return (
            <div key={one.stage} role="listitem">
              <div className="fv-stage">
                {lanes.length > 0 || consents.length > 0 ? <DownIcon /> : <RightIcon />}
                <StageIcon stage={one.stage} />
                <b>{one.name}</b>
                <span className={`fv-st fv-st-${word.tone}`} title={word.title}>{word.text}</span>
              </div>
              {lanes.length > 0 || consents.length > 0 ? (
                <ul className="fv-lanes">
                  {lanes.map((lane) => (
                    <LaneRow key={`${lane.lane}-${lane.task}`} lane={lane} task={row.id} onOpen={() => setView({ kind: "lane", lane: lane.lane })} />
                  ))}
                  {consents.map((consent) => <ReviewConsent key={consentKey(consent)} consent={consent} onChanged={onChanged} />)}
                </ul>
              ) : null}
            </div>
          );
        })}
      </div>

      {detail.same_engine_security_high ? <p className="fv-note">Same-engine Security review raises this task to High risk.</p> : null}
      <RequiredLanes task={row.id} name={row.name || "Untitled task"} onChanged={onChanged} />

      <RestartHistory id={row.id} />

      {/* A task refused at its start: why no engine was picked, and the way to choose another (frame acp-status-crew-start-refused). */}
      {row.could_not_start ? <RouteChoose row={row} reassign={write.reassign} /> : null}

      <div className="fv-two">
        <section className="fv-box" aria-label="Brief">
          <h3>Brief</h3>
          <dl>
            <dt>Purpose</dt>
            <dd>{detail.brief.purpose}</dd>
            <dt>Files</dt>
            <dd>{detail.brief.files.length === 0 ? "None" : detail.brief.files.join(", ")}</dd>
            <dt>Budget</dt>
            <dd>
              {detail.brief.budget_turns} turns · {detail.brief.budget_minutes} min
            </dd>
          </dl>
        </section>
        <section className="fv-box" aria-label="Route">
          <h3>Route</h3>
          {detail.route ? (
            <>
              <dl>
                <dt>Engine</dt>
                <dd>{detail.route.engine}</dd>
                <dt>Model</dt>
                <dd>{detail.route.model}</dd>
                <dt>Tier</dt>
                <dd>{detail.route.tier}</dd>
              </dl>
              <RouteRejected rejected={detail.route.rejected} />
            </>
          ) : (
            <p className="fv-muted">Not routed yet.</p>
          )}
        </section>
      </div>

      <section className="fv-sec" aria-label="Findings">
        <h3>Findings</h3>
        {detail.findings.length === 0 ? (
          <p className="fv-muted">No findings.</p>
        ) : (
          <ul className="fv-finds">
            {detail.findings.map((finding) => (
              <Finding key={finding.id} finding={finding} />
            ))}
          </ul>
        )}
      </section>

      <section className="fv-sec" aria-label="Gates">
        <h3>Gates</h3>
        {detail.gates.length === 0 ? (
          <p className="fv-muted">No gate has been decided yet.</p>
        ) : (
          <ul className="fv-gates">
            {detail.gates.map((gate, at) => (
              <li key={`${gate.stage}-${at}`}>
                <b>{gate.stage}</b>
                <span className="fv-badge">{plain(gate.decision)}</span>
                <span className="fv-muted">Decided by {decidedBy(gate)}</span>
                <span className="fv-muted">{when(gate.at)}</span>
                {final && gate.reason ? <span className="fv-reason">{gate.reason}</span> : null}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="fv-sec" aria-label="Rounds">
        <h3>Rounds</h3>
        <ol className="fv-rounds">
          {detail.rounds.map((one) => (
            <li key={one.n} className="fv-badge">
              Round {one.n} · {plain(one.state)}
            </li>
          ))}
        </ol>
      </section>

      <div className="fv-two">
        <section className="fv-box" aria-label="Merge and main">
          <h3>Merge and main</h3>
          {detail.merge ? (
            <dl>
              <dt>Merge</dt>
              <dd>{plain(detail.merge.state)}</dd>
              <dt>Risk</dt>
              <dd>{detail.merge.risk}</dd>
              <dt>Mode</dt>
              <dd>{detail.merge.mode}</dd>
              {detail.merge.reasons.length > 0 ? (
                <>
                  <dt>Why</dt>
                  <dd>{detail.merge.reasons.join(" · ")}</dd>
                </>
              ) : null}
              <dt>Main</dt>
              <dd>{detail.watch ? plain(detail.watch) : "Not merged"}</dd>
            </dl>
          ) : (
            <p className="fv-muted">Not merged yet.</p>
          )}
        </section>
        <section className="fv-box" aria-label="You">
          <h3>You</h3>
          {detail.you ? (
            <>
              <dl>
                <dt>Review</dt>
                <dd>{plain(detail.you.review_state)}</dd>
                {detail.you.due_unix != null ? (
                  <>
                    <dt>Review by</dt>
                    <dd>{when(new Date(detail.you.due_unix * 1000).toISOString())}</dd>
                  </>
                ) : null}
                {detail.you.needs_person ? (
                  <>
                    <dt>Needs you</dt>
                    <dd>{detail.you.needs_person}</dd>
                  </>
                ) : null}
              </dl>
              {detail.you.review_state === "waiting" ? (
                <button type="button" className="fv-off" disabled aria-description={NO_QUEUE} title={NO_QUEUE}>
                  Review
                </button>
              ) : null}
            </>
          ) : (
            <p className="fv-muted">Nothing to review yet.</p>
          )}
        </section>
      </div>
    </div>
  );
}

function LaneRow({ lane, task, onOpen }: { lane: FlowLane; task: string; onOpen(): void }) {
  const facts = laneFacts(lane).filter((fact) => fact !== "Same engine as author");
  return (
    <li>
      <button type="button" className="fv-lane-open" onClick={onOpen}>
        {lane.lane}
        {lane.engine ? ` · ${lane.engine}` : ""}
        {lane.model ? ` · ${lane.model}` : ""}
      </button>
      <span className="fv-n">{laneWord(lane)}</span>
      {facts.length > 0 ? <span className="fv-lane-facts">{facts.join(" · ")}</span> : null}
      {lane.same_engine ? <span className="fv-badge">Same engine as author</span> : null}
      {lane.same_engine_allowed_by ? <p className="fv-lane-facts">{lane.same_engine_allowed_by === "autopilot_full"
        ? "Autopilot Full: no other vendor is signed in. Separate lead-tier run. High risk."
        : "Allowed by you, once. Separate read-only run."}</p> : null}
      <LaneRule task={task} lane={lane.lane} />
    </li>
  );
}

function Finding({ finding }: { finding: FlowFinding }) {
  const isDismissed = Boolean(finding.dismissed) || finding.status === "dismissed";
  const statusWord = findingStatusWord(isDismissed ? "dismissed" : finding.status);
  return (
    <li className="fv-find">
      <div className="fv-find-top">
        <span className="fv-badge">{finding.severity}</span>
        <b>{finding.claim}</b>
        <span className="fv-badge">{isDismissed ? "Dismissed" : checkWord(finding.check)}</span>
      </div>
      <code className="fv-path">
        {finding.path}
        {finding.line > 0 ? `:${finding.line}` : ""}
      </code>
      <FindingDismissalNote dismissal={finding.dismissed} />
      <small className="fv-muted">
        {finding.lane} · round {finding.round} · {statusWord}
        {finding.commit ? (
          <>
            {" · "}
            <code className="fv-path" title={finding.commit}>{shortCommit(finding.commit)}</code>
          </>
        ) : null}
        {finding.blocks ? " · blocks" : ""}
      </small>
    </li>
  );
}
