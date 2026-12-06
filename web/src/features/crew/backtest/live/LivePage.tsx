import { useState, type ReactNode } from "react";
import type { Project } from "../../../../api/types";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import type { BacktestEstimate } from "../../../../generated/BacktestEstimate";
import type { BacktestSettings } from "../../../../generated/BacktestSettings";
import type { BacktestStartView } from "../../../../generated/BacktestStartView";
import { useWaited } from "../../../../lib/motion";
import type { AsyncState } from "../../../../lib/useAsync";
import { Loading } from "../../../../product/ui/states";
import { useNarrow } from "../../board/useWidth";
import { ProjectChip } from "../../escape/live/parts";
import { Frame } from "../../shared/Frame";
import { Ic } from "../../shared/parts";
import { useCrewHref } from "../../shared/nav";
import { SettingsEditor } from "./SettingsEditor";
import {
  count,
  settingsBudgetEntries,
  startBudgetEntries,
  startLaneKindText,
  startLaneTitle,
  startStateText,
  tokens,
} from "./model";
import { useBacktestEstimate, useBacktestStartView } from "./useBacktest";
import "./backtest-live.css";

const NO_HISTORY = "No merged pull request is old enough to replay yet";

function Row({ title, children, value }: { title: string; children: ReactNode; value: ReactNode }) {
  return (
    <div className="cx-setrow">
      <div>
        <b>{title}</b>
        <small>{children}</small>
      </div>
      {value}
    </div>
  );
}

const Value = ({ children }: { children: ReactNode }) => <span className="cx-sv cx-ro">{children}</span>;

function LineList({ children }: { children: ReactNode }) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "3px", width: "320px", maxWidth: "100%", fontSize: "12px", color: "var(--color-textSoft)" }}>
      {children}
    </div>
  );
}

function Line({ label, value, quiet }: { label: string; value: string; quiet?: boolean }) {
  return (
    <span style={{ display: "flex", gap: "10px", justifyContent: "space-between", minWidth: 0 }}>
      <i style={{ fontStyle: "normal", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis", minWidth: 0 }}>{label}</i>
      <b style={{ whiteSpace: "nowrap", flex: "none", fontWeight: quiet ? 400 : 500, color: quiet ? "var(--color-muted)" : "var(--color-text)" }}>{value}</b>
    </span>
  );
}

function Bars({ widths }: { widths: readonly [string, string] }) {
  return (
    <div aria-hidden="true" style={{ display: "flex", flexDirection: "column", gap: "8px", padding: "4px 0", width: "320px", maxWidth: "100%" }}>
      {widths.map((width) => (
        <span key={width} data-skeleton style={{ display: "block", height: "14px", width, borderRadius: "6px", background: "var(--color-sunken)" }} />
      ))}
    </div>
  );
}

function ReadingRows({ after }: { after: ReactNode }) {
  const slow = useWaited(true);
  return (
    <>
      <span className="sr-only" role="status" aria-label="Reading the lanes and budgets">Reading the lanes and budgets</span>
      <Row title="Which lanes" value={slow ? <Bars widths={["70%", "52%"]} /> : null}>
        Reading the configured lanes.
      </Row>
      <Row title="Run budget" value={slow ? <Bars widths={["46%", "60%"]} /> : null}>
        Reading the budget of each engine.
      </Row>
      <Row title="Last backtest" value={slow ? <Bars widths={["64%", "38%"]} /> : null}>
        Reading the last backtest.
      </Row>
      {after}
    </>
  );
}

function StartViewError({ failure, onRetry }: { failure: ApiFailure; onRetry: () => void }) {
  const detail = failure.code === NETWORK_ERROR ? failure.message : `${failure.code}: ${failure.message}`;
  const copy = () => {
    try {
      void navigator.clipboard?.writeText(detail).catch(() => undefined);
    } catch {
      /* no clipboard here: the text stays visible below */
    }
  };
  return (
    <div className="cx-setrow">
      <div style={{ display: "flex", flexDirection: "column", gap: "6px", gridColumn: "1/-1" }}>
        <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
          <Ic n="alert" sm />
          <span>Can’t read the lanes and budgets. The saved settings and last backtest can’t be read, so none is shown. Nothing was changed and no backtest was started.</span>
          <span className="cx-acts">
            <button type="button" className="cx-ghost" onClick={copy}>Copy the error</button>
            <button type="button" className="cx-btn" onClick={onRetry}>Try again</button>
          </span>
        </div>
        <small style={{ color: "var(--color-muted)" }}>{detail}</small>
      </div>
    </div>
  );
}

function StartViewRows({
  read,
  onRetry,
  onEdit,
  after,
}: {
  read: AsyncState<BacktestStartView>;
  onRetry: () => void;
  onEdit(): void;
  after: ReactNode;
}) {
  const href = useCrewHref();
  if (read.status === "loading") return <ReadingRows after={after} />;
  if (read.status === "error") {
    return (
      <>
        <StartViewError failure={read.error} onRetry={onRetry} />
        {after}
      </>
    );
  }
  const { run, settings } = read.data;
  const hasSavedSettings = settings.configured && settings.budgets.length > 0;
  const displayLanes = hasSavedSettings ? settings.lanes : (run?.lanes ?? []);
  const displayBudgets = hasSavedSettings ? settingsBudgetEntries(settings) : run ? startBudgetEntries(run) : [];
  const missingKind = !hasSavedSettings && (run?.lanes.some((lane) => lane.kind === null) ?? false);

  return (
    <>
      <Row
        title="Which lanes"
        value={
          displayLanes.length === 0 ? (
            <Value>Not set</Value>
          ) : (
            <LineList>
              {displayLanes.map((lane, index) => (
                <Line
                  key={`${lane.lane}:${lane.engine}:${index}`}
                  label={startLaneTitle(lane)}
                  value={startLaneKindText(lane.kind)}
                  quiet={lane.kind === null}
                />
              ))}
            </LineList>
          )
        }
      >
        {hasSavedSettings
          ? "Configured opt-in review lanes and checks for this project."
          : run
            ? "The lanes the last backtest ran, as it recorded them: lane, engine, model and kind."
            : "No lanes are configured for this project yet."}
        {missingKind ? " A lane recorded before kinds were kept reads Kind not recorded, never Review." : ""}
      </Row>
      <Row
        title="Run budget"
        value={
          <span style={{ display: "flex", alignItems: "center", gap: "10px", flexWrap: "wrap", justifyContent: "flex-end" }}>
            {displayBudgets.length === 0 ? (
              <Value>Not set</Value>
            ) : (
              <LineList>
                {displayBudgets.map((entry) => (
                  <Line key={entry.engine} label={`${entry.engine}: `} value={entry.tokens === null ? "Not set" : tokens(entry.tokens)} quiet={entry.tokens === null} />
                ))}
              </LineList>
            )}
            <button type="button" className="cx-ghost" onClick={onEdit}>
              {hasSavedSettings ? "Edit" : "Set a run budget"}
            </button>
          </span>
        }
      >
        Each engine has its own token budget, in its own unit and never added up. Crew pauses cleanly at the cap.
      </Row>
      {after}
      <Row
        title="Last backtest"
        value={
          run ? (
            <span style={{ display: "flex", alignItems: "center", gap: "10px", flexWrap: "wrap" }}>
              <span>{startStateText[run.state]}</span>
              <a className="cx-ghost" href={href({ page: "report", id: run.id })}>
                {run.state === "stopped" ? "Open the partial report" : "Open the report"}
              </a>
            </span>
          ) : (
            <Value>None yet</Value>
          )
        }
      >
        {run
          ? "The most recent backtest, in any state. Its date, the tokens it used and the lanes it scored are in its report."
          : "No backtest has run in this project yet."}
      </Row>
    </>
  );
}

function EstimateError({ failure, onRetry }: { failure: ApiFailure; onRetry: () => void }) {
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
        <span>Can’t read the estimate. The estimate for this project can’t be read, so nothing is shown. Nothing was changed and no backtest was started.</span>
        <span className="cx-acts">
          <button type="button" className="cx-ghost" onClick={copy}>Copy the error</button>
          <button type="button" className="cx-btn" onClick={onRetry}>Try again</button>
        </span>
      </div>
      <small style={{ color: "var(--color-muted)" }}>{detail}</small>
    </>
  );
}

function Rows({
  estimate,
  startView,
  onStartViewRetry,
  onEdit,
}: {
  estimate: BacktestEstimate;
  startView: AsyncState<BacktestStartView>;
  onStartViewRetry: () => void;
  onEdit: () => void;
}) {
  const href = useCrewHref();
  const none = estimate.eligible_prs === 0;
  const settings = startView.status === "ready" ? startView.data.settings : null;
  const historyDays = settings?.configured ? settings.history_days : estimate.history_days;
  return (
    <>
      <div>
        <Row title="What it replays" value={<Value>Reviews and checks</Value>}>
          The review lanes and the repo’s checks, on merged pull requests whose outcome is known. Never the builder: building isn’t repeatable, so a replay of it would measure nothing.
        </Row>
        <Row title="Which pull requests" value={<Value>{none ? "None yet" : `${count(estimate.eligible_prs)} pull requests · Last ${historyDays} days`}</Value>}>
          {none ? `No merged pull requests are ${estimate.outcome_days} days old or more yet. ` : ""}
          Merged pull requests from the last {historyDays} days that are {estimate.outcome_days} days old or more, so a revert or a fix has had time to happen. A pull request counts as escaped only when its escape is confirmed; a revert alone is a possible escape and is not counted.
        </Row>
        <Row title="Outcomes" value={<Value>{estimate.outcomes_measured ? "Measured" : "Not measured"}</Value>}>
          {estimate.outcomes_measured
            ? "Each lane is scored against the escapes it could have caught, from this project’s escape log."
            : "This project’s escape log can’t say, so the report shows finding counts only, never a zero."}
        </Row>
        <StartViewRows
          read={startView}
          onRetry={onStartViewRetry}
          onEdit={onEdit}
          after={
            <Row
              title="Estimate"
              value={
                none ? (
                  <button type="button" className="cx-ghost" disabled title={NO_HISTORY} aria-description={NO_HISTORY}>Open the estimate</button>
                ) : (
                  <a className="cx-ghost" href={href({ page: "estimate" })}>Open the estimate</a>
                )
              }
            >
              What a backtest would replay, before anything starts. Reads only: nothing runs and nothing is stored.
            </Row>
          }
        />
      </div>
      <div className="cx-fbx">
        <h6 aria-level={4}>What this tells you, and what it doesn’t</h6>
        <p>
          It replays the review lanes and the checks on pull requests that already merged, as they were at merge time, and compares them with what happened next. It never replays the builder: building isn’t repeatable, so a replay of it would measure nothing. A model’s review can differ from one run to the next, so each replay is one sample, not a promise. Crew makes no claim that one engine, or one vendor, reviews better. This is what happened on this repo, with the sample under every figure.
        </p>
      </div>
    </>
  );
}

/**
 * Settings › Crew › Reviewer backtest (`backtest-settings` and `backtest-settings-unset`):
 * manages opt-in per-project token budgets, lanes and history window (`project_preferences`)
 * without inventing defaults before a person sets them.
 */
export function LivePage({ project, projects, onPick }: { project: Project; projects: readonly Project[]; onPick(id: string): void }) {
  const estimateRead = useBacktestEstimate(project.id);
  const startViewRead = useBacktestStartView(project.id);
  const href = useCrewHref();
  const [ref, narrow] = useNarrow();
  const [editing, setEditing] = useState(false);

  const estimate = estimateRead.status === "ready" ? estimateRead.data : null;
  const startView = startViewRead.status === "ready" ? startViewRead.data : null;
  const settings: BacktestSettings | null = startView?.settings ?? null;
  const configured = Boolean(settings?.configured && settings.budgets.length > 0);
  const lastRun = startView?.run ?? null;

  const onSaved = () => {
    setEditing(false);
    void startViewRead.reload();
    void estimateRead.reload();
  };

  return (
    <Frame sheet live>
      <div ref={ref} className={`cx-cwsheet${narrow ? " cx-narrow" : ""}`} style={{ maxWidth: "760px" }}>
        <h3 style={{ margin: "0", fontSize: "16px", fontWeight: 500, color: "var(--color-text)" }}>
          Crew › Reviewer backtest
          <span className="cx-cwpv">Preview</span>
        </h3>
        <div style={{ display: "flex" }}>
          <ProjectChip name={project.name} projects={projects} current={project.id} onPick={onPick} />
        </div>
        <p style={{ margin: "0", color: "var(--color-muted)", fontSize: "13px", lineHeight: 1.5 }}>
          Which of your review lanes, and which engines, would have caught the changes that later turned out wrong in this repo? A backtest replays them on your own history and shows the counts.
        </p>
        {estimate?.running ? (
          <div className="cx-cwbn" style={{ margin: "0" }}>
            <Ic n="info" sm />
            <span>
              <b>A backtest is running.</b> Only one runs at a time: it finishes by itself.
            </span>
            <span className="cx-acts">
              <a className="cx-ghost" href={href({ page: "report", id: estimate.running })}>Open the running backtest</a>
            </span>
          </div>
        ) : !editing && startView && !configured ? (
          <div className="cx-cwbn" style={{ margin: "0" }} role="status">
            <Ic n="info" sm />
            <span>
              <b>No run budget is set, so a backtest can’t start.</b>{" Nothing has run, and no figure is shown."}
            </span>
            <span className="cx-acts">
              <button type="button" className="cx-btn" onClick={() => setEditing(true)}>Set a run budget</button>
            </span>
          </div>
        ) : !editing && configured ? (
          <div className="cx-cwbn" style={{ margin: "0" }}>
            <Ic n="info" sm />
            <span>
              {lastRun
                ? `Last backtest is ${startStateText[lastRun.state].toLowerCase()}. Opt-in per-engine token budgets are configured for ${project.name}.`
                : `Opt-in per-engine token budgets are configured for ${project.name}.`}
            </span>
            <span className="cx-acts">
              {lastRun ? (
                <a className="cx-ghost" href={href({ page: "report", id: lastRun.id })}>
                  {lastRun.state === "stopped" ? "Open the partial report" : "Open the report"}
                </a>
              ) : null}
              {estimate && estimate.eligible_prs === 0 ? (
                <button type="button" className="cx-btn" disabled title={NO_HISTORY} aria-description={NO_HISTORY}>Run a backtest</button>
              ) : (
                <a className="cx-btn" href={href({ page: "estimate" })}>Run a backtest</a>
              )}
            </span>
          </div>
        ) : null}
        {editing && settings ? (
          <SettingsEditor
            project={project.id}
            settings={settings}
            run={lastRun}
            onCancel={() => setEditing(false)}
            onSaved={onSaved}
          />
        ) : (
          <>
            {estimateRead.status === "loading" ? <Loading label="Reading the backtest estimate" rows={3} /> : null}
            {estimateRead.status === "error" ? <EstimateError failure={estimateRead.error} onRetry={() => void estimateRead.reload()} /> : null}
            {estimate ? (
              <Rows
                estimate={estimate}
                startView={startViewRead}
                onStartViewRetry={() => void startViewRead.reload()}
                onEdit={() => setEditing(true)}
              />
            ) : null}
          </>
        )}
      </div>
    </Frame>
  );
}
