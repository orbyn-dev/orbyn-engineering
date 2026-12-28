import { useEffect, useId, useRef, useState } from "react";
import type { EngineUsage } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { NativeButton, StatusPill } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { usageSpendSummary } from "../usageModel";
import "./usageBudgets.css";

const ALERT_THRESHOLDS = ["50", "75", "80", "90"].map((value) => ({ value, label: `${value}%` }));
const usd = (amount: number | null) => amount === null ? "Unavailable" : (amount > 0 && amount < 0.01 ? "<$0.01" : `$${amount.toFixed(2)}`);

/** Inline local budget tracker and cap editor directly inside #/usage (replaces separate Settings > Budgets tab). */
export function UsageBudgetEditor({ engines, days }: { engines: readonly EngineUsage[]; days: number }) {
  const spendCaps = useUi((state) => state.spendCaps);
  const setPrefs = useUi((state) => state.setPrefs);
  const [editing, setEditing] = useState(false);
  const [dailyDraft, setDailyDraft] = useState(() => (spendCaps.dailyCapUsd === null ? "" : String(spendCaps.dailyCapUsd)));
  const [monthlyDraft, setMonthlyDraft] = useState(() => (spendCaps.monthlyCapUsd === null ? "" : String(spendCaps.monthlyCapUsd)));
  const dailyId = useId();
  const monthlyId = useId();
  const editorId = useId();
  const containerRef = useRef<HTMLDivElement>(null);
  const toggleBtnRef = useRef<HTMLButtonElement>(null);
  const restoreFocusRef = useRef(false);

  useEffect(() => {
    if (editing || !restoreFocusRef.current) return;
    restoreFocusRef.current = false;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || (containerRef.current?.contains(active) ?? false)) {
      toggleBtnRef.current?.focus();
    }
  }, [editing]);

  useEffect(() => {
    setDailyDraft(spendCaps.dailyCapUsd === null ? "" : String(spendCaps.dailyCapUsd));
  }, [spendCaps.dailyCapUsd]);
  useEffect(() => {
    setMonthlyDraft(spendCaps.monthlyCapUsd === null ? "" : String(spendCaps.monthlyCapUsd));
  }, [spendCaps.monthlyCapUsd]);

  const commitCap = (field: "dailyCapUsd" | "monthlyCapUsd", raw: string) => {
    const latestCaps = useUi.getState().spendCaps;
    const trimmed = raw.trim();
    const setDraft = field === "dailyCapUsd" ? setDailyDraft : setMonthlyDraft;
    if (trimmed === "") {
      setPrefs({ spendCaps: { ...latestCaps, [field]: null } });
      return;
    }
    const parsed = Number(trimmed);
    if (!Number.isFinite(parsed) || parsed < 0.01 || parsed > 100_000) {
      setDraft(latestCaps[field] === null ? "" : String(latestCaps[field]));
      return;
    }
    const rounded = Math.round(parsed * 100) / 100;
    setPrefs({ spendCaps: { ...latestCaps, [field]: rounded } });
    setDraft(String(rounded));
  };

  const hasCap = spendCaps.monthlyCapUsd !== null || spendCaps.dailyCapUsd !== null;
  const { periodCost, dailyCost, otherCurrencies } = usageSpendSummary(engines, days);
  const cap = spendCaps.monthlyCapUsd ?? spendCaps.dailyCapUsd ?? 0;
  const spent = spendCaps.monthlyCapUsd !== null ? periodCost : dailyCost;
  const pct = spent !== null && cap > 0 ? Math.max(0, Math.min(100, Math.round((spent / cap) * 100))) : 0;
  const over = spent !== null && cap > 0 && spent >= cap;
  const warn = cap > 0 && pct >= spendCaps.alertAtPercent;
  const dCap = spendCaps.dailyCapUsd;
  const dPct = dailyCost !== null && dCap && dCap > 0 ? Math.max(0, Math.min(100, Math.round((dailyCost / dCap) * 100))) : 0;
  const dOver = dailyCost !== null && dCap !== null && dCap > 0 && dailyCost >= dCap;
  const dWarn = dCap !== null && dPct >= spendCaps.alertAtPercent;
  const tone = over ? "over" : warn ? "warn" : "normal";

  return (
    <div
      ref={containerRef}
      className="usage-callout usage-spend-caps"
      data-usage-spend-caps="true"
      onKeyDown={(event) => {
        if (event.key === "Escape" && editing) {
          event.stopPropagation();
          const active = document.activeElement;
          restoreFocusRef.current = !active || active === document.body || active === document.documentElement || (containerRef.current?.contains(active) ?? false);
          setEditing(false);
        }
      }}
    >
      {hasCap ? (
        <>
          <div className="usage-spend-head">
            <span className="usage-spend-figure">
              <b>{spendCaps.monthlyCapUsd !== null ? (days === 30 ? "Monthly budget" : `${days}-day spend vs monthly cap`) : "Daily budget"}</b>
              {" · "}
              {usd(spent)} / {usd(cap)}
              {otherCurrencies ? " · Known USD only" : ""}
              {spendCaps.monthlyCapUsd !== null && dCap !== null ? ` · Today: ${usd(dailyCost)} / ${usd(dCap)}` : ""}
            </span>
            <span className="usage-spend-actions">
              {over ? <StatusPill tone="failed" label="Cap reached" /> : warn ? <StatusPill tone="waiting" label={`At ${pct}%`} /> : null}
              {spendCaps.monthlyCapUsd !== null && dCap !== null ? (
                dOver ? <StatusPill tone="failed" label="Daily cap reached" /> : dWarn ? <StatusPill tone="waiting" label={`Daily at ${dPct}%`} /> : null
              ) : null}
              <NativeButton
                ref={toggleBtnRef}
                size="sm"
                variant="secondary"
                className="usage-spend-edit-btn"
                aria-expanded={editing}
                aria-controls={editing ? editorId : undefined}
                onClick={() => setEditing((prev) => !prev)}
              >
                {editing ? "Done" : "Edit budget"}
              </NativeButton>
            </span>
          </div>
          {spent !== null ? (
            <div
              className="usage-spend-track"
              role="progressbar"
              aria-label={`Spend budget usage: ${usd(spent)} of ${usd(cap)}${otherCurrencies ? ", known USD only" : ""}`}
              aria-valuenow={pct}
              aria-valuemin={0}
              aria-valuemax={100}
            >
              <div className="usage-spend-fill" data-tone={tone} style={{ width: `${pct}%` }} />
            </div>
          ) : null}
        </>
      ) : (
        <div className="usage-spend-empty">
          <span className="usage-spend-empty-copy">
            <b>Local budget</b> · No spend cap set yet. Today: {usd(dailyCost)} · {days}-day: {usd(periodCost)}{otherCurrencies ? " · Known USD only" : ""}
          </span>
          <NativeButton
            ref={toggleBtnRef}
            size="sm"
            variant="secondary"
            className="usage-spend-edit-btn"
            aria-expanded={editing}
            aria-controls={editing ? editorId : undefined}
            onClick={() => setEditing((prev) => !prev)}
          >
            {editing ? "Done" : "Set budget"}
          </NativeButton>
        </div>
      )}

      {editing ? (
        <div
          id={editorId}
          role="region"
          aria-label="Edit local budget"
          className="usage-spend-editor"
          data-usage-budget-editor="open"
        >
          <div className="usage-spend-field">
            <label htmlFor={dailyId}>Daily cap ($)</label>
            <span className="usage-spend-input-wrap">
              <span className="t3" aria-hidden>$</span>
              <input
                id={dailyId}
                type="number"
                min={0.01}
                max={100000}
                step="any"
                aria-label="Daily cap ($)"
                placeholder="Off"
                value={dailyDraft}
                onChange={(e) => setDailyDraft(e.target.value)}
                onBlur={() => commitCap("dailyCapUsd", dailyDraft)}
                onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); } }}
              />
            </span>
          </div>
          <div className="usage-spend-field">
            <label htmlFor={monthlyId}>Monthly cap ($)</label>
            <span className="usage-spend-input-wrap">
              <span className="t3" aria-hidden>$</span>
              <input
                id={monthlyId}
                type="number"
                min={0.01}
                max={100000}
                step="any"
                aria-label="Monthly cap ($)"
                placeholder="Off"
                value={monthlyDraft}
                onChange={(e) => setMonthlyDraft(e.target.value)}
                onBlur={() => commitCap("monthlyCapUsd", monthlyDraft)}
                onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); } }}
              />
            </span>
          </div>
          <div className="usage-spend-field">
            <span className="usage-spend-field-label">Alert at</span>
            <Segmented
              label="Alert at"
              value={String(spendCaps.alertAtPercent)}
              options={ALERT_THRESHOLDS}
              onChange={(next) => setPrefs({ spendCaps: { ...useUi.getState().spendCaps, alertAtPercent: Number(next) } })}
            />
          </div>
        </div>
      ) : null}
    </div>
  );
}
