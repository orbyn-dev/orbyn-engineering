import { useState } from "react";
import type { BacktestEstimate } from "../../../../generated/BacktestEstimate";
import type { BacktestLaneInput } from "../../../../generated/BacktestLaneInput";
import type { BacktestSettings } from "../../../../generated/BacktestSettings";
import { Dialog } from "../../../../ui/Dialog";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { budgetForEngine, count, tokens } from "./model";

type Option = "days" | "raise" | "one";

/**
 * `backtest-over-budget` modal dialog: shown when deterministic per-engine token estimates exceed saved
 * run budgets. Offers three explicit resolutions without spending past budget.
 */
export function OverBudgetDialog({
  estimate,
  settings,
  busy,
  error,
  onClose,
  onUseDays,
  onRaiseBudgets,
  onRunOneLane,
}: {
  estimate: BacktestEstimate;
  settings: BacktestSettings;
  busy: boolean;
  error: string | null;
  onClose(): void;
  onUseDays(days: number): void;
  onRaiseBudgets(): void;
  onRunOneLane(lane: BacktestLaneInput): void;
}) {
  const href = useCrewHref();
  const [selected, setSelected] = useState<Option>("days");
  const [laneIndex, setLaneIndex] = useState(0);
  const overrunByEngine = new Map(estimate.over_budget.map((o) => [o.engine, o]));
  const targetDays = estimate.history_days > 180 ? 180 : Math.max(30, Math.floor(estimate.history_days / 2));
  const daysTitle = targetDays === 180 ? "Use the last 180 days instead" : `Use the last ${targetDays} days instead`;
  const daysButton = targetDays === 180 ? "Use the last 180 days" : `Use the last ${targetDays} days`;

  const availableLanes: BacktestLaneInput[] =
    settings.lanes.length > 0
      ? settings.lanes
      : estimate.lanes.map((l) => ({ lane: l.lane, engine: l.engine, model: l.model, kind: "review" }));
  const chosenLane = availableLanes[laneIndex] ?? availableLanes[0];

  const applySelected = () => {
    if (busy) return;
    if (selected === "days") {
      onUseDays(targetDays);
    } else if (selected === "raise") {
      onRaiseBudgets();
    } else if (chosenLane) {
      onRunOneLane(chosenLane);
    }
  };

  const primaryLabel =
    selected === "days" ? daysButton : selected === "raise" ? (busy ? "Saving…" : "Raise the budgets") : "Run one lane";

  return (
    <Dialog
      title={
        <>
          {"This backtest is over your budget "}
          <span className="cx-st cx-warn">
            <i className="cx-sd" />
            Needs you
          </span>
        </>
      }
      className="cx-cwdlg cx-bt-dlg cx-bt-over-budget"
      busy={busy}
      onClose={onClose}
      footer={
        <>
          <a className="cx-ghost" style={{ marginRight: "auto" }} href={href({ page: "backtest" })}>
            Settings
          </a>
          <button type="button" className="cx-ghost" data-dialog-focus disabled={busy} onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="cx-btn"
            disabled={busy || (selected === "one" && !chosenLane)}
            onClick={applySelected}
          >
            {primaryLabel}
          </button>
        </>
      }
    >
      <p>
        You chose the last {estimate.history_days} days: {count(estimate.eligible_prs)} pull requests.{" "}
        {estimate.over_budget.length === 1
          ? `The estimate for ${estimate.over_budget[0]?.engine} is above its run budget`
          : "The estimate for each engine is above its run budget"}
        , so Crew hasn’t started. Nothing has run.
      </p>
      {error ? (
        <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
          <Ic n="alert" sm />
          <span>{error}</span>
        </div>
      ) : null}
      <div className="cx-aptb" style={{ gridTemplateColumns: "minmax(0,1.7fr) minmax(0,.8fr) minmax(0,1.1fr) minmax(0,1fr)" }}>
        <div className="cx-h">Lane</div>
        <div className="cx-h">Replays</div>
        <div className="cx-h">Estimate</div>
        <div className="cx-h">Your budget</div>
        {estimate.lanes.flatMap((lane, index) => {
          const budget = budgetForEngine(settings.budgets, lane.engine);
          const overrun = overrunByEngine.get(lane.engine);
          const budgetLabel = budget === null ? "Not set" : tokens(budget);
          const statusLabel = overrun ? `over by ${tokens(overrun.over_by_tokens)}` : budget === null ? "" : "within it";
          return [
            <div key={`${lane.lane}:${lane.engine}:${index}:lane`}>
              <b>{`${lane.lane} · ${lane.engine} · ${lane.model}`}</b>
            </div>,
            <div key={`${lane.lane}:${lane.engine}:${index}:replays`}>
              <b className="cx-bt-wide">{count(lane.replays)} reviews</b>
              <small className="cx-bt-narrow">{`Replays: ${count(lane.replays)} reviews`}</small>
            </div>,
            <div key={`${lane.lane}:${lane.engine}:${index}:estimate`}>
              <b className="cx-bt-wide">{lane.estimated_tokens > 0 ? `about ${tokens(lane.estimated_tokens)}` : "No tokens"}</b>
              <small className="cx-bt-narrow">
                {`Estimate: ${lane.estimated_tokens > 0 ? `about ${tokens(lane.estimated_tokens)}` : "No tokens"}`}
              </small>
            </div>,
            <div key={`${lane.lane}:${lane.engine}:${index}:budget`}>
              <b className="cx-bt-wide">{budgetLabel}</b>
              {statusLabel ? <small className="cx-bt-wide">{statusLabel}</small> : null}
              <small className="cx-bt-narrow">{`Your budget: ${budgetLabel}${statusLabel ? ` · ${statusLabel}` : ""}`}</small>
            </div>,
          ];
        })}
      </div>
      <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
        <button
          type="button"
          className={`cx-t14opt${selected === "days" ? " cx-on" : ""}`}
          style={{ textAlign: "left", border: 0, cursor: "pointer", width: "100%" }}
          aria-pressed={selected === "days"}
          disabled={busy}
          onClick={() => setSelected("days")}
        >
          <Ic n="check2" sm />
          <span>
            <b>{daysTitle}</b>
            <small>Updates the history window and re-estimates against your saved budgets.</small>
          </span>
        </button>
        <button
          type="button"
          className={`cx-t14opt${selected === "raise" ? " cx-on" : ""}`}
          style={{ textAlign: "left", border: 0, cursor: "pointer", width: "100%" }}
          aria-pressed={selected === "raise"}
          disabled={busy}
          onClick={() => setSelected("raise")}
        >
          <Ic n="edit" sm />
          <span>
            <b>Raise the budgets</b>
            <small>
              {estimate.over_budget
                .map((o) => `To ${tokens(o.estimated_tokens)} for ${o.engine}`)
                .join(", ")}
              . Updates your saved project settings.
            </small>
          </span>
        </button>
        <button
          type="button"
          className={`cx-t14opt${selected === "one" ? " cx-on" : ""}`}
          style={{ textAlign: "left", border: 0, cursor: "pointer", width: "100%" }}
          aria-pressed={selected === "one"}
          disabled={busy || availableLanes.length === 0}
          onClick={() => setSelected("one")}
        >
          <Ic n="minus" sm />
          <span>
            <b>Run one lane</b>
            <small>Choose one lane to replay and re-estimate. The others stay unrun.</small>
          </span>
        </button>
        {selected === "one" && availableLanes.length > 0 ? (
          <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", paddingLeft: "24px" }}>
            <select
              aria-label="Choose lane to replay"
              className="cx-sv"
              style={{ border: "1px solid var(--color-borderStrong)" }}
              value={laneIndex}
              disabled={busy}
              onChange={(e) => setLaneIndex(Number(e.target.value))}
            >
              {availableLanes.map((l, idx) => (
                <option key={`${l.lane}:${l.engine}:${idx}`} value={idx}>
                  {`${l.lane} · ${l.engine} · ${l.model}`}
                </option>
              ))}
            </select>
          </div>
        ) : null}
      </div>
    </Dialog>
  );
}
