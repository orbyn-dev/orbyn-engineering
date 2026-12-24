import { useEffect, useState } from "react";
import { useAsync } from "../../../lib/useAsync";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { LinkButton } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { defaultProviderLabel, usageSpendSummary } from "../../usage";
import { api } from "../api";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";

const ALERT_THRESHOLDS = ["50", "75", "80", "90"].map((value) => ({ value, label: `${value}%` }));
const usd = (amount: number) => (amount > 0 && amount < 0.01 ? "<$0.01" : `$${amount.toFixed(2)}`);
const fmtTok = (n: number) => (n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1_000 ? `${Math.round(n / 1_000)}k` : String(n));

/** Consolidated Usage & Budgets tab: local spend tracker, visual cap/alerts, and token/cost breakdown. */
export function UsageBudgetsSection() {
  const spendCaps = useUi((state) => state.spendCaps), setPrefs = useUi((state) => state.setPrefs);
  const workspaceEngines = useWorkspace((state) => state.engines.data);
  const nameOf = (id: string) => workspaceEngines?.find((engine) => engine.id === id)?.name ?? defaultProviderLabel(id);
  const usage = useAsync("settings-usage-budgets", (signal) => api.usage(30, signal, "all"), { keep: true });
  const [dailyDraft, setDailyDraft] = useState(() => (spendCaps.dailyCapUsd === null ? "" : String(spendCaps.dailyCapUsd)));
  const [monthlyDraft, setMonthlyDraft] = useState(() => (spendCaps.monthlyCapUsd === null ? "" : String(spendCaps.monthlyCapUsd)));
  useEffect(() => { setDailyDraft(spendCaps.dailyCapUsd === null ? "" : String(spendCaps.dailyCapUsd)); }, [spendCaps.dailyCapUsd]);
  useEffect(() => { setMonthlyDraft(spendCaps.monthlyCapUsd === null ? "" : String(spendCaps.monthlyCapUsd)); }, [spendCaps.monthlyCapUsd]);
  const summary = usageSpendSummary(usage.data?.engines ?? [], 30);
  const { monthlyCapUsd: monthlyCap, dailyCapUsd: dailyCap } = spendCaps;
  const monthlyPct = monthlyCap && monthlyCap > 0 ? Math.max(0, Math.min(100, Math.round((summary.periodCost / monthlyCap) * 100))) : 0;
  const alertReached = monthlyCap !== null && monthlyCap > 0 && monthlyPct >= spendCaps.alertAtPercent;
  const capReached = monthlyCap !== null && monthlyCap > 0 && summary.periodCost >= monthlyCap;
  const go = (next: Parameters<typeof navigate>[0]) => (e: React.MouseEvent<HTMLAnchorElement>) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate(next); } };
  const commitCap = (field: "dailyCapUsd" | "monthlyCapUsd", raw: string) => {
    const trimmed = raw.trim(), setDraft = field === "dailyCapUsd" ? setDailyDraft : setMonthlyDraft;
    if (trimmed === "") { setPrefs({ spendCaps: { ...spendCaps, [field]: null } }); return; }
    const parsed = Number(trimmed);
    if (!Number.isFinite(parsed) || parsed < 0.01 || parsed > 100_000) { setDraft(spendCaps[field] === null ? "" : String(spendCaps[field])); return; }
    const rounded = Math.round(parsed * 100) / 100;
    setPrefs({ spendCaps: { ...spendCaps, [field]: rounded } }); setDraft(String(rounded));
  };

  return (
    <>
      <SettingGroup title="Local budget tracker & visual caps">
        <div className="settings-budget-card" data-usage-budgets="dollar-caps">
          <div className="settings-budget-head">
            <div><strong>Monthly budget usage</strong><p className="setting-line-desc">Today: {usd(summary.dailyCost)}{dailyCap !== null ? ` / ${usd(dailyCap)} daily target` : ""}</p></div>
            <div className="settings-budget-badges">
              <StatusPill tone={capReached ? "failed" : alertReached ? "waiting" : "idle"} label={monthlyCap !== null ? `${usd(summary.periodCost)} / ${usd(monthlyCap)}` : `${usd(summary.periodCost)} (no cap)`} />
              {capReached ? <StatusPill tone="failed" label="Cap reached" /> : alertReached ? <StatusPill tone="waiting" label={`At ${monthlyPct}%`} /> : null}
            </div>
          </div>
          <div className="settings-budget-meter" role="progressbar" aria-label={monthlyCap !== null ? `Monthly budget usage: ${usd(summary.periodCost)} of ${usd(monthlyCap)}` : `Monthly spend: ${usd(summary.periodCost)}`} aria-valuenow={monthlyPct} aria-valuemin={0} aria-valuemax={100}><i style={{ width: `${monthlyPct}%` }} data-tone={capReached ? "bad" : alertReached ? "wait" : "good"} /></div>
          <p className="setting-line-desc">{monthlyCap !== null ? `Tracks local UI spend meter against ${usd(monthlyCap)} and highlights at ${spendCaps.alertAtPercent}% (provider billing limits are configured in your provider dashboard).` : "Set a daily or monthly target below to track spend and highlight visual alerts in the UI."}</p>
        </div>
        {([["budgets-daily-cap", "dailyCapUsd", "Daily cap ($)", "Optional local daily spend target across providers. Leave empty for none.", dailyDraft, setDailyDraft], ["budgets-monthly-cap", "monthlyCapUsd", "Monthly cap ($)", "Local monthly spend target tracked against the progress bar above.", monthlyDraft, setMonthlyDraft]] as const).map(([id, field, aria, desc, val, setVal]) => (
          <SettingRow key={id} settingId={id} title={settingsLabel(id)} description={desc}><span className="unit-field"><span className="t3" aria-hidden>$</span><input type="number" min={0.01} max={100000} step="any" aria-label={aria} placeholder="Off" value={val} onChange={(e) => setVal(e.target.value)} onBlur={() => commitCap(field, val)} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); } }} /></span></SettingRow>
        ))}
        <SettingRow settingId="budgets-alert-threshold" title={settingsLabel("budgets-alert-threshold")} description="Highlight the local spend meter in Settings and Usage before reaching your target."><Segmented label="Alert at" value={String(spendCaps.alertAtPercent)} options={ALERT_THRESHOLDS} onChange={(next) => setPrefs({ spendCaps: { ...spendCaps, alertAtPercent: Number(next) } })} /></SettingRow>
      </SettingGroup>
      <SettingGroup title="Token & cost breakdown">
        <SettingRow title="30-day usage overview" description={`${fmtTok(summary.totalTokens)} tokens · ${usd(summary.periodCost)} estimated across ${summary.byProvider.length} active ${summary.byProvider.length === 1 ? "provider" : "providers"}.`}><LinkButton small href={routeHref({ name: "usage" })} onClick={go({ name: "usage" })}>Open Usage analytics</LinkButton></SettingRow>
        {summary.byProvider.map((p) => (
          <SettingRow key={p.id} title={nameOf(p.id)} description={`${fmtTok(p.tokens)} tokens`}>
            <span className={p.cost === null ? "setting-line-desc" : "mono"}>{p.cost === null ? "Unpriced" : usd(p.cost)}</span>
          </SettingRow>
        ))}
        <SettingRow title="Crew turn budgets" description="Per-project turn caps and limits live under Crew & Bots."><LinkButton small href={routeHref({ name: "settings", section: "crew" })} onClick={go({ name: "settings", section: "crew" })}>Crew &amp; Bots</LinkButton></SettingRow>
      </SettingGroup>
    </>
  );
}
