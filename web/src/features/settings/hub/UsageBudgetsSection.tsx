import { useState } from "react";
import type { EngineUsage } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { LinkButton } from "../../../ui/controls";
import { StatusPill, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { api } from "../api";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";

const ALERT_THRESHOLDS = ["50", "75", "80", "90"].map((value) => ({ value, label: `${value}%` }));
const usd = (amount: number) => `$${amount.toFixed(2)}`;
const fmtTok = (n: number) => (n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1_000 ? `${Math.round(n / 1_000)}k` : String(n));

function summarizeUsage(engines: readonly EngineUsage[]) {
  const today = new Date().toISOString().slice(0, 10);
  let monthlyCost = 0, dailyCost = 0, totalTokens = 0;
  const byProvider: { id: string; tokens: number; cost: number }[] = [];
  for (const engine of engines) {
    const cost = engine.reported_cost ?? engine.estimated_cost ?? 0;
    let tokens = 0;
    for (const day of engine.days) {
      tokens += Number(day.tokens ?? 0);
      if (day.date === today) dailyCost += day.reported_cost ?? day.estimated_cost ?? 0;
    }
    monthlyCost += cost; totalTokens += tokens;
    if (tokens > 0 || cost > 0) byProvider.push({ id: engine.engine, tokens, cost });
  }
  return { monthlyCost, dailyCost, totalTokens, byProvider };
}

/** Consolidated Usage & Budgets tab: dollar spend caps, alert progress bar, and token/cost breakdown. */
export function UsageBudgetsSection() {
  const spendCaps = useUi((state) => state.spendCaps);
  const setPrefs = useUi((state) => state.setPrefs);
  const usage = useAsync("settings-usage-budgets", (signal) => api.usage(30, signal, "all"), { keep: true });
  const [dailyDraft, setDailyDraft] = useState(() => (spendCaps.dailyCapUsd === null ? "" : String(spendCaps.dailyCapUsd)));
  const [monthlyDraft, setMonthlyDraft] = useState(() => (spendCaps.monthlyCapUsd === null ? "" : String(spendCaps.monthlyCapUsd)));
  const summary = summarizeUsage(usage.data?.engines ?? []);
  const { monthlyCapUsd: monthlyCap, dailyCapUsd: dailyCap } = spendCaps;
  const monthlyPct = monthlyCap && monthlyCap > 0 ? Math.min(100, Math.round((summary.monthlyCost / monthlyCap) * 100)) : 0;
  const alertReached = monthlyCap !== null && monthlyCap > 0 && monthlyPct >= spendCaps.alertAtPercent;
  const capReached = monthlyCap !== null && monthlyCap > 0 && summary.monthlyCost >= monthlyCap;

  const commitCap = (field: "dailyCapUsd" | "monthlyCapUsd", raw: string) => {
    const trimmed = raw.trim();
    const setDraft = field === "dailyCapUsd" ? setDailyDraft : setMonthlyDraft;
    if (trimmed === "") { setPrefs({ spendCaps: { ...spendCaps, [field]: null } }); return; }
    const parsed = Number(trimmed);
    if (!Number.isFinite(parsed) || parsed <= 0 || parsed > 100_000) { setDraft(spendCaps[field] === null ? "" : String(spendCaps[field])); return; }
    const rounded = Math.round(parsed * 100) / 100;
    setPrefs({ spendCaps: { ...spendCaps, [field]: rounded } }); setDraft(String(rounded));
  };

  return (
    <>
      <SettingGroup title="Dollar spend caps & alerts">
        <div className="settings-budget-card" data-usage-budgets="dollar-caps">
          <div className="settings-budget-head">
            <div><strong>Monthly budget usage</strong><p className="setting-line-desc">Today: {usd(summary.dailyCost)}{dailyCap !== null ? ` / ${usd(dailyCap)} daily cap` : ""}</p></div>
            <div className="settings-budget-badges">
              <StatusPill tone={capReached ? "failed" : alertReached ? "waiting" : "idle"} label={monthlyCap !== null ? `${usd(summary.monthlyCost)} / ${usd(monthlyCap)}` : `${usd(summary.monthlyCost)} (no cap)`} />
              {capReached ? <StatusPill tone="failed" label="Cap reached" /> : alertReached ? <StatusPill tone="waiting" label={`At ${monthlyPct}%`} /> : null}
            </div>
          </div>
          <div className="settings-budget-meter" role="progressbar" aria-label={monthlyCap !== null ? `Monthly budget usage: ${usd(summary.monthlyCost)} of ${usd(monthlyCap)}` : `Monthly spend: ${usd(summary.monthlyCost)}`} aria-valuenow={monthlyPct} aria-valuemin={0} aria-valuemax={100}>
            <i style={{ width: `${monthlyPct}%` }} data-tone={capReached ? "bad" : alertReached ? "wait" : "good"} />
          </div>
          <p className="setting-line-desc">{monthlyCap !== null ? `Monthly dollar cap ${usd(monthlyCap)} · Alert at ${spendCaps.alertAtPercent}%${spendCaps.pauseCrewAtLimit ? " · Pause Crew runs at 100%" : ""}.` : "Set a daily or monthly dollar cap below to track spend and receive alerts."}</p>
        </div>
        {([
          ["budgets-daily-cap", "dailyCapUsd", "Daily cap ($)", "Optional daily dollar limit across providers. Leave empty for no daily cap.", dailyDraft, setDailyDraft],
          ["budgets-monthly-cap", "monthlyCapUsd", "Monthly cap ($)", "Monthly dollar limit tracked against the live progress bar above.", monthlyDraft, setMonthlyDraft],
        ] as const).map(([id, field, aria, desc, val, setVal]) => (
          <SettingRow key={id} settingId={id} title={settingsLabel(id)} description={desc}>
            <span className="unit-field"><span className="t3" aria-hidden>$</span>
              <input type="number" min={1} max={100000} step="any" aria-label={aria} placeholder="Off" value={val} onChange={(e) => setVal(e.target.value)} onBlur={() => commitCap(field, val)} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); } }} />
            </span>
          </SettingRow>
        ))}
        <SettingRow settingId="budgets-alert-threshold" title={settingsLabel("budgets-alert-threshold")} description="Warn before hitting your monthly dollar cap.">
          <Segmented label="Alert at" value={String(spendCaps.alertAtPercent)} options={ALERT_THRESHOLDS} onChange={(next) => setPrefs({ spendCaps: { ...spendCaps, alertAtPercent: Number(next) } })} />
        </SettingRow>
        <SettingRow title="Pause Crew runs at 100%" description="Stop starting new Crew tasks automatically when the monthly dollar cap is reached.">
          <ToggleSwitch className="setting-toggle-bare" label="Pause Crew runs at 100%" checked={spendCaps.pauseCrewAtLimit} onChange={(checked) => setPrefs({ spendCaps: { ...spendCaps, pauseCrewAtLimit: checked } })} />
        </SettingRow>
      </SettingGroup>
      <SettingGroup title="Token & cost breakdown">
        <SettingRow title="30-day usage overview" description={`${fmtTok(summary.totalTokens)} tokens · ${usd(summary.monthlyCost)} estimated across ${summary.byProvider.length} active provider(s).`}>
          <LinkButton small href={routeHref({ name: "usage" })} onClick={(e) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate({ name: "usage" }); } }}>Open Usage analytics</LinkButton>
        </SettingRow>
        {summary.byProvider.map((p) => <SettingRow key={p.id} title={p.id} description={`${fmtTok(p.tokens)} tokens`}><span className="mono">{usd(p.cost)}</span></SettingRow>)}
      </SettingGroup>
      <PreferenceGroups groups={[{ title: "Turn budget", rows: [{ key: "crew_turn_budget", title: "Crew turn budget", description: "Turns each crew may spend before new tasks pause; 0 means no turn budget." }] }]} />
    </>
  );
}
