import { useState } from "react";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import type { BacktestEngineBudget } from "../../../../generated/BacktestEngineBudget";
import type { BacktestLaneInput } from "../../../../generated/BacktestLaneInput";
import type { BacktestLaneKind } from "../../../../generated/BacktestLaneKind";
import type { BacktestSettings } from "../../../../generated/BacktestSettings";
import type { BacktestStartRun } from "../../../../generated/BacktestStartRun";
import { toFailure } from "../../../../lib/useAsync";
import { NativeSelect, type NativeSelectOption } from "../../../../ui/native";
import { Ic } from "../../shared/parts";
import { backtestApi } from "./api";
import { tokens } from "./model";

type DraftLane = { lane: string; engine: string; model: string; kind: BacktestLaneKind };

const STARTER_LANE: DraftLane = { lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" };
const DEFAULT_TOKENS = 1_500_000;
const LANE_KIND_OPTIONS: readonly NativeSelectOption[] = [
  { value: "review", label: "Review" },
  { value: "check", label: "Check" },
];

function initialDraft(settings: BacktestSettings, run: BacktestStartRun | null) {
  const sourceLanes: DraftLane[] =
    settings.configured && settings.lanes.length > 0
      ? settings.lanes.map((l) => ({ ...l }))
      : run && run.lanes.length > 0
        ? run.lanes.map((l) => ({ lane: l.lane, engine: l.engine, model: l.model, kind: l.kind ?? "review" }))
        : [{ ...STARTER_LANE }];
  const existingBudgets = settings.configured ? settings.budgets : (run?.budgets ?? []);
  const budgetMap = new Map<string, string>(existingBudgets.map((b) => [b.engine, String(b.tokens)]));
  for (const lane of sourceLanes) {
    if (!budgetMap.has(lane.engine)) budgetMap.set(lane.engine, String(DEFAULT_TOKENS));
  }
  return {
    historyDays: String(settings.configured ? settings.history_days : 180),
    lanes: sourceLanes,
    budgets: Object.fromEntries(budgetMap) as Record<string, string>,
  };
}

function saveFailure(failure: ApiFailure): string {
  return failure.code === NETWORK_ERROR
    ? "Check that the Orbyn service is running. Your changes are still here, and nothing was saved."
    : failure.message;
}

/**
 * Inline opt-in editor for per-project reviewer backtest settings: history window (1–365 days),
 * lanes (review or check, never builder), and per-engine token caps (never summed).
 */
export function SettingsEditor({
  project,
  settings,
  run,
  onCancel,
  onSaved,
}: {
  project: string;
  settings: BacktestSettings;
  run: BacktestStartRun | null;
  onCancel(): void;
  onSaved(saved: BacktestSettings): void;
}) {
  const init = initialDraft(settings, run);
  const [historyDays, setHistoryDays] = useState(init.historyDays);
  const [lanes, setLanes] = useState<DraftLane[]>(init.lanes);
  const [budgets, setBudgets] = useState<Record<string, string>>(init.budgets);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<ApiFailure | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);

  const uniqueEngines = [...new Set(lanes.map((l) => l.engine.trim()).filter(Boolean))];

  const updateLane = (index: number, patch: Partial<DraftLane>) => {
    const nextLanes = lanes.map((row, i) => (i === index ? { ...row, ...patch } : row));
    setLanes(nextLanes);
    if (patch.engine !== undefined) {
      const engine = patch.engine.trim();
      if (engine && !(engine in budgets)) {
        setBudgets((prev) => ({ ...prev, [engine]: String(DEFAULT_TOKENS) }));
      }
    }
    setFailure(null);
    setLocalError(null);
  };

  const addLane = () => {
    setLanes((prev) => [...prev, { lane: "", engine: "claude", model: "", kind: "review" }]);
    setFailure(null);
    setLocalError(null);
  };

  const removeLane = (index: number) => {
    setLanes((prev) => prev.filter((_, i) => i !== index));
    setFailure(null);
    setLocalError(null);
  };

  const submit = () => {
    if (saving) return;
    const days = Number(historyDays.trim());
    if (!Number.isInteger(days) || days < 1 || days > 365) {
      setLocalError("Enter a history window from 1 to 365 days.");
      return;
    }
    const cleanLanes: BacktestLaneInput[] = lanes.map((l) => ({
      lane: l.lane.trim(),
      engine: l.engine.trim(),
      model: l.model.trim(),
      kind: l.kind,
    }));
    const parsedBudgets: BacktestEngineBudget[] = [];
    for (const engine of uniqueEngines) {
      const raw = (budgets[engine] ?? "").trim();
      const amount = Number(raw);
      if (!/^\d+$/.test(raw) || !Number.isSafeInteger(amount) || amount < 1) {
        setLocalError(`Enter a positive whole token budget for ${engine}.`);
        return;
      }
      parsedBudgets.push({ engine, tokens: amount });
    }
    setSaving(true);
    setFailure(null);
    setLocalError(null);
    void backtestApi
      .saveSettings({
        project,
        history_days: days,
        lanes: cleanLanes,
        budgets: parsedBudgets,
      })
      .then((saved) => {
        setSaving(false);
        onSaved(saved);
      })
      .catch((error: unknown) => {
        setSaving(false);
        setFailure(toFailure(error));
      });
  };

  const errorMessage = localError ?? (failure ? saveFailure(failure) : null);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
      {errorMessage ? (
        <div className="cx-cwbn cx-red" style={{ margin: "0", alignItems: "flex-start" }} role="alert">
          <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
          <span className="cx-why">
            <b>Can’t save backtest settings</b>
            <span>{errorMessage}</span>
          </span>
        </div>
      ) : null}
      <div>
        <div className="cx-setrow">
          <div>
            <b>History window</b>
            <small>Pull requests merged from 30 days ago up to this many days back (1 to 365, default 180).</small>
          </div>
          <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
            <input
              type="number"
              min={1}
              max={365}
              aria-label="History window in days"
              className="cx-sv"
              style={{ width: "84px", border: "1px solid var(--color-borderStrong)" }}
              value={historyDays}
              disabled={saving}
              onChange={(e) => {
                setHistoryDays(e.target.value);
                setFailure(null);
                setLocalError(null);
              }}
            />
            <span style={{ fontSize: "12px", color: "var(--color-muted)" }}>days</span>
          </span>
        </div>
        <div className="cx-setrow">
          <div>
            <b>Which lanes</b>
            <small>Opt-in review lanes or checks to replay (never a builder).</small>
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: "6px", width: "100%" }}>
            {lanes.map((lane, index) => (
              <div key={index} style={{ display: "flex", gap: "6px", flexWrap: "wrap", alignItems: "center" }}>
                <input
                  type="text"
                  aria-label={`Lane ${index + 1} name`}
                  placeholder="lane"
                  className="cx-sv"
                  style={{ width: "108px", border: "1px solid var(--color-borderStrong)" }}
                  value={lane.lane}
                  disabled={saving}
                  onChange={(e) => updateLane(index, { lane: e.target.value })}
                />
                <input
                  type="text"
                  aria-label={`Lane ${index + 1} engine`}
                  placeholder="engine"
                  className="cx-sv"
                  style={{ width: "92px", border: "1px solid var(--color-borderStrong)" }}
                  value={lane.engine}
                  disabled={saving}
                  onChange={(e) => updateLane(index, { engine: e.target.value })}
                />
                <input
                  type="text"
                  aria-label={`Lane ${index + 1} model`}
                  placeholder="model"
                  className="cx-sv"
                  style={{ width: "110px", border: "1px solid var(--color-borderStrong)" }}
                  value={lane.model}
                  disabled={saving}
                  onChange={(e) => updateLane(index, { model: e.target.value })}
                />
                <NativeSelect
                  ariaLabel={`Lane ${index + 1} kind`}
                  className="cx-sv"
                  options={LANE_KIND_OPTIONS}
                  value={lane.kind}
                  disabled={saving}
                  onChange={(value) => updateLane(index, { kind: value as BacktestLaneKind })}
                />
                {lanes.length > 1 ? (
                  <button type="button" className="cx-ghost" aria-label={`Remove lane ${index + 1}`} disabled={saving} onClick={() => removeLane(index)}>
                    Remove
                  </button>
                ) : null}
              </div>
            ))}
            <div>
              <button type="button" className="cx-ghost" disabled={saving} onClick={addLane}>
                Add lane
              </button>
            </div>
          </div>
        </div>
        <div className="cx-setrow">
          <div>
            <b>Run budget</b>
            <small>Token cap per engine, in each engine’s own unit and never added up.</small>
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: "6px", width: "100%" }}>
            {uniqueEngines.length === 0 ? (
              <span className="cx-sv cx-ro">Add a lane first</span>
            ) : (
              uniqueEngines.map((engine) => {
                const raw = budgets[engine] ?? "";
                const parsed = /^\d+$/.test(raw.trim()) ? Number(raw.trim()) : 0;
                return (
                  <div key={engine} style={{ display: "flex", gap: "8px", alignItems: "center", flexWrap: "wrap" }}>
                    <span style={{ minWidth: "76px", fontSize: "12px", fontWeight: 500 }}>{engine}</span>
                    <input
                      type="number"
                      min={1}
                      aria-label={`Token budget for ${engine}`}
                      className="cx-sv"
                      style={{ width: "130px", border: "1px solid var(--color-borderStrong)" }}
                      value={raw}
                      disabled={saving}
                      onChange={(e) => {
                        const value = e.target.value;
                        setBudgets((prev) => ({ ...prev, [engine]: value }));
                        setFailure(null);
                        setLocalError(null);
                      }}
                    />
                    <span style={{ fontSize: "11.5px", color: "var(--color-muted)" }}>
                      {parsed > 0 ? tokens(parsed) : "tokens"}
                    </span>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </div>
      <div className="cx-editfoot">
        <span className="cx-hint">Stored on this device per project. Never synced.</span>
        <span className="cx-acts">
          <button type="button" className="cx-ghost" disabled={saving} onClick={onCancel}>
            Cancel
          </button>
          <button type="button" className="cx-btn" disabled={saving || uniqueEngines.length === 0} onClick={submit}>
            {saving ? "Saving…" : "Save"}
          </button>
        </span>
      </div>
    </div>
  );
}
