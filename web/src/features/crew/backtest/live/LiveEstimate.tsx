import { useState } from "react";
import type { Project } from "../../../../api/types";
import type { BacktestLaneInput } from "../../../../generated/BacktestLaneInput";
import type { BacktestSettings } from "../../../../generated/BacktestSettings";
import { toFailure } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { ProjectChip } from "../../escape/live/parts";
import { Dialog } from "../../../../ui/Dialog";
import { NativeSelect } from "../../../../ui/native";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { OverBudgetDialog } from "./OverBudgetDialog";
import { backtestApi } from "./api";
import { budgetForEngine, count, tokens } from "./model";
import { useBacktestEstimate, useBacktestStartView } from "./useBacktest";
import "./backtest-live.css";

const DAY_CHOICES = [30, 90, 180, 365] as const;

function Outcomes({ measured }: { measured: boolean }) {
  return measured ? (
    <span><b>Outcomes: Measured from the escape log.</b> Each lane is scored against the escapes it could have caught.</span>
  ) : (
    <span><b>Outcomes: Not measured.</b> This project’s escape log can’t say, so the report shows finding counts only, never a zero.</span>
  );
}

/**
 * Reviewer backtest estimate & start screen (`backtest-estimate` + `backtest-over-budget`):
 * shows per-lane replays and deterministic token estimates vs configured per-engine budgets,
 * opens `OverBudgetDialog` when an engine exceeds its cap, and wires `Start the backtest`
 * (surfacing 422 Unsupported cleanly when no live `LaneRunner` is attached).
 */
export function LiveEstimate({ project, projects, onPick }: { project: Project; projects: readonly Project[]; onPick(id: string): void }) {
  const href = useCrewHref();
  const [historyDaysOverride, setHistoryDaysOverride] = useState<number | undefined>(undefined);
  const [lanesOverride, setLanesOverride] = useState<BacktestLaneInput[] | undefined>(undefined);
  const [dialog, setDialog] = useState(true);
  const [busy, setBusy] = useState(false);
  const [startMessage, setStartMessage] = useState<string | null>(null);
  const [startUnsupported, setStartUnsupported] = useState(false);

  const startViewRead = useBacktestStartView(project.id);
  const read = useBacktestEstimate(project.id, {
    historyDays: historyDaysOverride,
    lanes: lanesOverride,
  });

  const estimate = read.status === "ready" ? read.data : null;
  const settings: BacktestSettings | null = startViewRead.status === "ready" ? startViewRead.data.settings : null;
  const configured = Boolean(settings?.configured && settings.budgets.length > 0);
  const effectiveDays = historyDaysOverride ?? settings?.history_days ?? estimate?.history_days ?? 180;
  const dayChoices = DAY_CHOICES.includes(effectiveDays as (typeof DAY_CHOICES)[number])
    ? [...DAY_CHOICES]
    : [...DAY_CHOICES, effectiveDays].sort((a, b) => a - b);

  const activeLanes: BacktestLaneInput[] =
    lanesOverride ?? (settings?.configured ? settings.lanes : []);

  const openRunning = (id: string) => {
    window.location.hash = href({ page: "report", id });
  };

  const handleUseDays = (days: number) => {
    setStartMessage(null);
    setStartUnsupported(false);
    setHistoryDaysOverride(days);
  };

  const handleRaiseBudgets = () => {
    if (!settings || !estimate || busy) return;
    const overrunMap = new Map(estimate.over_budget.map((o) => [o.engine, o]));
    const nextBudgets = settings.budgets.map((b) => {
      const over = overrunMap.get(b.engine);
      return over ? { engine: b.engine, tokens: Math.max(b.tokens, over.estimated_tokens) } : b;
    });
    setBusy(true);
    setStartMessage(null);
    setStartUnsupported(false);
    void backtestApi
      .saveSettings({
        project: project.id,
        history_days: estimate.history_days,
        lanes: settings.lanes,
        budgets: nextBudgets,
      })
      .then(() => {
        setBusy(false);
        void startViewRead.reload();
        void read.reload();
      })
      .catch((error: unknown) => {
        setBusy(false);
        setStartMessage(toFailure(error).message);
      });
  };

  const handleRunOneLane = (lane: BacktestLaneInput) => {
    setStartMessage(null);
    setStartUnsupported(false);
    setLanesOverride([lane]);
  };

  const handleStart = () => {
    if (!settings || !configured || activeLanes.length === 0 || busy) return;
    const activeEngines = new Set(activeLanes.map((l) => l.engine));
    const budgets = settings.budgets.filter((b) => activeEngines.has(b.engine));
    setBusy(true);
    setStartMessage(null);
    setStartUnsupported(false);
    void backtestApi
      .start({
        project: project.id,
        lanes: activeLanes,
        budgets,
      })
      .then((run) => {
        setBusy(false);
        openRunning(run.id);
      })
      .catch((error: unknown) => {
        setBusy(false);
        const failure = toFailure(error);
        setStartUnsupported(failure.status === 422 || failure.code === "unsupported");
        setStartMessage(failure.message);
      });
  };

  const isOverBudget = Boolean(estimate && estimate.over_budget.length > 0 && settings);

  return (
    <Frame live height={760}>
      <div className="cx-cwpg">
        <div className="cx-flcr">
          <span>Dashboard</span>
          <Ic n="right" sm />
          <b>Reviewer backtest</b>
        </div>
        <div className="cx-t14pg">
          <div className="cx-t10hd">
            <b>Reviewer backtest</b>
            <span className="cx-rtag cx-lo">This device only</span>
            <span className="cx-t10sp">
              <ProjectChip name={project.name} projects={projects} current={project.id} onPick={onPick} />
              <NativeSelect
                ariaLabel="History window in days"
                className="cx-t10sel"
                options={dayChoices.map((d) => ({ value: String(d), label: `Last ${d} days` }))}
                value={String(effectiveDays)}
                onChange={(value) => {
                  setHistoryDaysOverride(Number(value));
                  setStartMessage(null);
                }}
              />
              <a className="cx-ghost" href={href({ page: "backtest" })}>Settings</a>
              <button
                type="button"
                className="cx-btn"
                disabled={!estimate || estimate.eligible_prs === 0}
                title={!estimate ? "Reading the estimate" : estimate.eligible_prs === 0 ? "No merged pull request is old enough to replay yet" : undefined}
                aria-description={!estimate || estimate.eligible_prs === 0 ? "No merged pull request is old enough to replay yet" : undefined}
                onClick={() => {
                  setStartMessage(null);
                  setDialog(true);
                }}
              >
                Run a backtest
              </button>
            </span>
          </div>
          {read.status === "loading" ? <Loading label="Reading the backtest estimate" rows={4} /> : null}
          {read.status === "error" ? <ErrorState title="Can’t read the estimate" failure={read.error} onRetry={() => void read.reload()} /> : null}
          {estimate ? (
            <>
              {estimate.running ? (
                <div className="cx-cwbn" style={{ margin: "0" }}>
                  <Ic n="info" sm />
                  <span>
                    <b>A backtest is running.</b> Only one runs at a time: it finishes by itself.
                  </span>
                  <span className="cx-acts">
                    <button type="button" className="cx-ghost" onClick={() => openRunning(estimate.running ?? "")}>Open the running backtest</button>
                  </span>
                </div>
              ) : settings && !configured ? (
                <div className="cx-cwbn" style={{ margin: "0" }}>
                  <Ic n="info" sm />
                  <span>
                    <b>No run budget is set, so a backtest can’t start.</b> Nothing has run, and no figure is shown.
                  </span>
                  <span className="cx-acts">
                    <a className="cx-ghost" href={href({ page: "backtest" })}>Set a run budget</a>
                  </span>
                </div>
              ) : dialog ? null : (
                <div className="cx-cwbn" style={{ margin: "0" }}>
                  <Ic n="info" sm />
                  <span>No backtest is running here. Choose Run a backtest to see what it would replay.</span>
                </div>
              )}
              <div className="cx-fbx">
                <h6>The last {estimate.history_days} days</h6>
                <p>
                  <span>
                    {estimate.eligible_prs === 0
                      ? `No merged pull requests are ${estimate.outcome_days} days old or more yet.`
                      : `${count(estimate.eligible_prs)} merged pull requests are ${estimate.outcome_days} days old or more.`}
                  </span>{" "}
                  {estimate.eligible_prs > 0 && estimate.eligible_prs < 5 ? (
                    <span style={{ color: "var(--color-muted)" }}>
                      Low history ({count(estimate.eligible_prs)} PRs): recall shows from 5 escapes and precision from 10 findings.{" "}
                    </span>
                  ) : null}
                  <Outcomes measured={estimate.outcomes_measured} />
                </p>
              </div>
              {estimate.lanes.length > 0 && settings ? (
                <div className="cx-aptb cx-bt-estimate" style={{ gridTemplateColumns: "minmax(0,1.7fr) minmax(0,.8fr) minmax(0,1.1fr) minmax(0,1fr)" }}>
                  <div className="cx-h">Lane</div>
                  <div className="cx-h">Replays</div>
                  <div className="cx-h">Estimate</div>
                  <div className="cx-h">Your budget</div>
                  {estimate.lanes.flatMap((lane, index) => {
                    const cap = budgetForEngine(settings.budgets, lane.engine);
                    const unit = activeLanes[index]?.kind === "check" ? "runs" : "reviews";
                    const replaysText = `${count(lane.replays)} ${unit}`;
                    const estText = lane.estimated_tokens > 0 ? `about ${tokens(lane.estimated_tokens)}` : "No tokens";
                    const capText = cap === null ? "Not set" : tokens(cap);
                    return [
                      <div key={`${lane.lane}:${lane.engine}:${index}:l`}><b>{`${lane.lane} · ${lane.engine} · ${lane.model}`}</b></div>,
                      <div key={`${lane.lane}:${lane.engine}:${index}:r`}>
                        <b className="cx-bt-wide">{replaysText}</b>
                        <small className="cx-bt-narrow">{`Replays: ${replaysText}`}</small>
                      </div>,
                      <div key={`${lane.lane}:${lane.engine}:${index}:e`}>
                        <b className="cx-bt-wide">{estText}</b>
                        <small className="cx-bt-narrow">{`Estimate: ${estText}`}</small>
                      </div>,
                      <div key={`${lane.lane}:${lane.engine}:${index}:b`}>
                        <b className="cx-bt-wide">{capText}</b>
                        <small className="cx-bt-narrow">{`Your budget: ${capText}`}</small>
                      </div>,
                    ];
                  })}
                </div>
              ) : null}
            </>
          ) : null}
        </div>
        {estimate && estimate.eligible_prs > 0 && dialog && isOverBudget && settings ? (
          <OverBudgetDialog
            estimate={estimate}
            settings={settings}
            busy={busy}
            error={startMessage}
            onClose={() => setDialog(false)}
            onUseDays={handleUseDays}
            onRaiseBudgets={handleRaiseBudgets}
            onRunOneLane={handleRunOneLane}
          />
        ) : null}
        {estimate && estimate.eligible_prs > 0 && dialog && !isOverBudget ? (
          <Dialog
            title="Run a reviewer backtest"
            className="cx-cwdlg cx-bt-dlg"
            busy={busy}
            onClose={() => setDialog(false)}
            footer={
              <>
                {lanesOverride ? (
                  <button type="button" className="cx-ghost" style={{ marginRight: "auto" }} disabled={busy} onClick={() => setLanesOverride(undefined)}>
                    All lanes
                  </button>
                ) : null}
                <button type="button" className="cx-ghost" data-dialog-focus disabled={busy} onClick={() => setDialog(false)}>Cancel</button>
                <button
                  type="button"
                  className="cx-btn"
                  disabled={busy || !configured || activeLanes.length === 0 || Boolean(estimate.running)}
                  title={!configured ? "Set a run budget in Settings before starting" : undefined}
                  onClick={handleStart}
                >
                  {busy ? "Starting…" : "Start the backtest"}
                </button>
              </>
            }
          >
            <p>
              Crew would replay the review lanes and the checks on {count(estimate.eligible_prs)} merged pull requests in {project.name} (the last{" "}
              {estimate.history_days} days, {estimate.outcome_days} days old or more). It never replays the builder, and nothing is merged, reverted
              or changed.
            </p>
            {estimate.outcomes_measured ? null : (
              <div className="cx-cwbn" style={{ margin: "0" }}>
                <Ic n="info" sm />
                <span>This project’s escape log can’t say, so the report will show finding counts only, never a zero.</span>
              </div>
            )}
            {startMessage ? (
              <div className={startUnsupported ? "cx-cwbn" : "cx-cwbn cx-red"} style={{ margin: "0" }} role={startUnsupported ? "status" : "alert"}>
                <Ic n={startUnsupported ? "info" : "alert"} sm />
                <span>{startMessage}</span>
              </div>
            ) : null}
            {!configured ? (
              <div className="cx-t14opt">
                <Ic n="info" sm />
                <span>
                  <b>No run budget is set, so a backtest can’t start.</b>
                  <small>
                    {" Configure opt-in lanes and per-engine token budgets in "}
                    <a href={href({ page: "backtest" })}>Settings › Crew › Reviewer backtest</a>
                    {" before starting."}
                  </small>
                </span>
              </div>
            ) : estimate.lanes.length > 0 && settings ? (
              <div className="cx-aptb" style={{ gridTemplateColumns: "minmax(0,1.7fr) minmax(0,.8fr) minmax(0,1.1fr) minmax(0,1fr)" }}>
                <div className="cx-h">Lane</div>
                <div className="cx-h">Replays</div>
                <div className="cx-h">Estimate</div>
                <div className="cx-h">Your budget</div>
                {estimate.lanes.flatMap((lane, index) => {
                  const cap = budgetForEngine(settings.budgets, lane.engine);
                  const unit = activeLanes[index]?.kind === "check" ? "runs" : "reviews";
                  const replaysText = `${count(lane.replays)} ${unit}`;
                  return [
                    <div key={`${lane.lane}:${lane.engine}:${index}:dl`}><b>{`${lane.lane} · ${lane.engine} · ${lane.model}`}</b></div>,
                    <div key={`${lane.lane}:${lane.engine}:${index}:dr`}><b className="cx-bt-wide">{replaysText}</b><small className="cx-bt-narrow">{`Replays: ${replaysText}`}</small></div>,
                    <div key={`${lane.lane}:${lane.engine}:${index}:de`}><b className="cx-bt-wide">{lane.estimated_tokens > 0 ? `about ${tokens(lane.estimated_tokens)}` : "No tokens"}</b><small className="cx-bt-narrow">{`Estimate: ${lane.estimated_tokens > 0 ? `about ${tokens(lane.estimated_tokens)}` : "No tokens"}`}</small></div>,
                    <div key={`${lane.lane}:${lane.engine}:${index}:db`}><b className="cx-bt-wide">{cap === null ? "Not set" : tokens(cap)}</b><small className="cx-bt-wide">{cap === null ? "" : "within it"}</small><small className="cx-bt-narrow">{`Your budget: ${cap === null ? "Not set" : tokens(cap)}`}</small></div>,
                  ];
                })}
              </div>
            ) : null}
          </Dialog>
        ) : null}
      </div>
    </Frame>
  );
}
