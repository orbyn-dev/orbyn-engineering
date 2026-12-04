import { ChevronDown, RefreshCw } from "lucide-react";
import "./usage.css";
import { useEffect, useId, useRef, useState } from "react";
import { tabKeys } from "../../ui/tabKeys";
import { api } from "./api";
import { useCommand } from "../../product/shell/shortcuts";
import { useWaited } from "../../lib/motion";
import { readJson, writeJson } from "../../lib/storage";
import { under } from "../../lib/dataRefresh";
import { useAsync } from "../../lib/useAsync";
import { useWorkspace } from "../../product/state/workspace";
import { Button, IconButton } from "../../ui/controls";
import { Menu } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { PageBar } from "../../product/ui/PageBar";
import { ErrorState, Loading } from "../../product/ui/states";
import { useUsageReport } from "./useUsageReport";
import { USAGE_PERIODS, type UsageDays, type UsageMetric } from "./usageModel";
import { UsageView } from "./UsageView";
import { Segment } from "./UsageParts";
import { ScanLine, foundEngines, isStale } from "./UsageEnv";
import { LIMITS_WAIT_MS, LimitsAsking, LimitsView } from "./UsageLimits";
import { engineLimitsKey, forgetLimits, limitsRefreshOn, readLimits } from "../../lib/limitsStore";
import { useLimitsChecked } from "../../lib/limitsChecked";
import { LimitsAge, LimitsFailure, LimitsRefresh } from "../../product/ui/LimitsChecked";

const PREFS_KEY = "orbyn.usage.v1";

/** Set once a usage report has loaded, so only the first visit says the history is being read. */
const SEEN_KEY = "orbyn.usage.seen.v1";

const METRICS: { id: "cost" | "tokens"; label: string }[] = [
  { id: "cost", label: "Cost" },
  { id: "tokens", label: "Tokens" },
];

/** What agents used, by day, provider and model, and the limits that matter most. */
export function UsagePage() {
  const saved = readJson<{ days?: UsageDays; metric?: UsageMetric }>(PREFS_KEY);
  const [days, setDays] = useState<UsageDays>(saved?.days ?? 30);
  const [metric, setMetric] = useState<UsageMetric>(saved?.metric ?? "tokens");
  const [only, setOnly] = useState<string | null>(null);
  const tabsId = useId();
  const lastMetric = useRef<"cost" | "tokens">(saved?.metric && saved.metric !== "limits" ? saved.metric : "tokens");
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [envMenu, setEnvMenu] = useState<{ x: number; y: number } | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const engines = useWorkspace((state) => state.engines.data);
  const nameOf = (id: string) => engines?.find((engine) => engine.id === id)?.name ?? id;

  const usage = useUsageReport(days);
  const [firstVisit] = useState(() => readJson<boolean>(SEEN_KEY) !== true);
  useEffect(() => {
    if (usage.data) writeJson(SEEN_KEY, true);
  }, [usage.data]);
  // A load that finishes inside 400 ms shows the report with no motion. A longer one shows
  // the static skeleton first, and the report then fades in over it.
  const loadingFirst = usage.pending && !usage.data;
  const skeletonShown = useWaited(loadingFirst);
  const [revealed, setRevealed] = useState(false);
  useEffect(() => {
    if (loadingFirst) setRevealed(skeletonShown);
  }, [loadingFirst, skeletonShown]);
  // A refresh dims the figures only if it outlasts the same wait.
  const dimmed = useWaited(usage.pending && usage.data !== null);
  const limits = useAsync(`limits:${metric === "limits"}`, (signal, context) =>
    metric === "limits" ? readLimits("overview", (force) => api.limits(force, signal), { force: context.force, signal }) : Promise.resolve(null),
  { fresh: true, keepOnManual: true, refreshOn: metric === "limits" ? limitsRefreshOn(under("limits"), () => "overview") : undefined },
);
  const checked = useLimitsChecked("overview", limits);

  // An engine that never answers must not leave the tab loading for good.
  const limitsChecking = useWaited(metric === "limits" && limits.status === "loading");
  const limitsSlow = useWaited(metric === "limits" && limits.status === "loading", LIMITS_WAIT_MS);

  useEffect(() => {
    if (metric !== "limits") lastMetric.current = metric;
    writeJson(PREFS_KEY, { days, metric });
  }, [days, metric]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.target instanceof HTMLElement && event.target.closest("input, textarea, select, [contenteditable='true']")) return;
      const next = { c: "cost", t: "tokens", l: "limits" }[event.key.toLowerCase()] as UsageMetric | undefined;
      if (next) setMetric(next);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  useCommand("usage.period.day", () => setDays(1));
  useCommand("usage.period.week", () => setDays(7));
  useCommand("usage.period.month", () => setDays(30));
  useCommand("usage.period.quarter", () => setDays(90));

  const refresh = async () => {
    if (metric !== "limits") {
      await usage.refresh();
      return;
    }
    setRefreshing(true);
    try {
      await limits.reloadNow();
    } finally {
      setRefreshing(false);
    }
  };

  // Asks one engine and shows what the page now holds; the other engines are not asked. The read goes through the
  // shared store, so the composer panel and the details row showing the same engine answer from it too.
  const retry = async (engine: string) => {
    try {
      await readLimits(engineLimitsKey(engine), (force) => api.engineLimits(engine, force), { force: true });
    } catch {
      /* the page reads the failure again below */
    }
    // The one engine now has a newer answer than the page's memory of the overview.
    forgetLimits("overview");
    void limits.reload();
  };
  const check = async () => {
    await Promise.all([useWorkspace.getState().refreshEngines(), refresh()]);
  };

  const providers = foundEngines(usage.data);
  const now = Date.now();
  const stale = usage.data !== null && isStale(usage.data, now);
  const pending = metric === "limits" ? refreshing : usage.pending;

  return (
    <section className="usage-page" aria-label="Usage">
      <PageBar
        actions={
          metric === "limits" ? (
            <>
              <LimitsAge checked={checked} />
              <LimitsRefresh checked={checked} busy={refreshing} onRefresh={() => void refresh()} />
            </>
          ) : (
            <IconButton label="Refresh usage" disabled={pending} onClick={() => void refresh()}>
              <RefreshCw size={14} className={pending ? "spin" : undefined} aria-hidden />
            </IconButton>
          )
        }
      >
        <h1 tabIndex={-1} data-page-title>
          Usage
        </h1>
      </PageBar>
      <div
        className="usage-tabs"
        role="tablist"
        aria-label="Usage view"
        onKeyDown={(event) => tabKeys(event, (at) => setMetric(at === 1 ? "limits" : lastMetric.current))}
      >
        {(["usage", "limits"] as const).map((tab) => (
          <button
            key={tab}
            type="button"
            role="tab"
            id={`${tabsId}-${tab}`}
            aria-controls={`${tabsId}-panel`}
            aria-selected={(metric === "limits") === (tab === "limits")}
            tabIndex={(metric === "limits") === (tab === "limits") ? 0 : -1}
            onClick={() => setMetric(tab === "limits" ? "limits" : lastMetric.current)}
          >
            {tab === "limits" ? "Limits" : "Usage"}
          </button>
        ))}
      </div>
      {metric === "limits" ? null : (
        <div className="usage-filters">
          <button
            type="button"
            className="usage-picker usage-env"
            aria-haspopup="menu"
            aria-label="Environment"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setEnvMenu({ x: rect.left, y: rect.bottom + 4 });
            }}
          >
            This computer
            <ChevronDown size={14} aria-hidden />
          </button>
          <Segment
            label="Usage period"
            value={days}
            options={USAGE_PERIODS.map((period) => ({ value: period.days, label: period.label }))}
            onChange={setDays}
          />
          <button
            type="button"
            className="usage-picker"
            aria-haspopup="menu"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setMenu({ x: rect.left, y: rect.bottom + 4 });
            }}
          >
            {only ? nameOf(only) : "All providers"}
            <ChevronDown size={14} aria-hidden />
          </button>
          <Segment
            label="Usage metric"
            value={metric}
            options={METRICS.map((entry) => ({ value: entry.id, label: entry.label }))}
            onChange={setMetric}
          />
        </div>
      )}
      <div className="usage-scroll" role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${metric === "limits" ? "limits" : "usage"}`}>
        {metric === "limits" ? (
          limits.status === "error" && !limits.data ? (
            <ErrorState title="Couldn't load limits" failure={limits.error} onRetry={limits.reload} />
          ) : limits.status !== "loading" && limits.data ? (
            <>
              <LimitsFailure checked={checked} onRetry={() => void refresh()} />
              <LimitsView data={limits.data} nameOf={nameOf} engines={engines} onCheck={() => void check()} onRetry={(engine) => void retry(engine)} />
            </>
          ) : limitsSlow ? (
            <div className="usage-body">
              <p className="usage-note" role="status">
                Limits didn{"\u2019"}t answer in time.{" "}
                <Button small onClick={limits.reload}>Try again</Button>
              </p>
            </div>
          ) : limitsChecking && engines?.some((engine) => engine.id === "codex" && engine.installed) ? (
            // Codex is asked through its own app-server: its row waits, the others stay (usage-claude-windows-loading).
            <LimitsAsking nameOf={nameOf} engines={engines} />
          ) : limitsChecking ? (
            // Limits can take a few seconds: after the 400 ms wait a line says so (usage-first-load).
            <div className="usage-body usage-first" role="status">
              <p>Checking your limits…</p>
            </div>
          ) : (
            <div className="usage-body">
              <Loading label="Loading limits" rows={3} />
            </div>
          )
        ) : (
          <div className="usage-history" data-refreshing={dimmed || undefined} data-stale={stale || undefined}>
            {usage.pending && usage.data ? <p className="usage-refresh-status" role="status">Refreshing usage…</p> : null}
            {usage.data ? <ScanLine report={usage.data} stale={stale} now={now} pending={usage.pending} nameOf={nameOf} onScan={() => void usage.refresh()} /> : null}
            {usage.error ? (
              <ErrorState
                title={usage.data ? "Couldn't refresh usage" : "Couldn't load usage"}
                failure={usage.error}
                onRetry={usage.data ? usage.refresh : usage.reload}
              />
            ) : null}
            <div aria-busy={usage.pending}>
              {usage.data ? (
                <div className="usage-data" data-reveal={revealed || undefined}>
                  <UsageView report={usage.data} metric={metric} days={days} only={only} nameOf={nameOf} onSaved={() => void usage.reload()} />
                </div>
              ) : usage.pending && firstVisit && skeletonShown ? (
                // The first scan reads the whole history, which takes a while and happens once (usage-first-load).
                <div className="usage-body usage-first" role="status">
                  <p>Reading your history…</p>
                  <p className="usage-note">This happens once.</p>
                </div>
              ) : usage.pending ? (
                <div className="usage-body"><Loading label="Loading usage" rows={4} /></div>
              ) : null}
            </div>
          </div>
        )}
      </div>
      <Presence>{envMenu ? (
        <Menu
          {...envMenu}
          label="Environment"
          onClose={() => setEnvMenu(null)}
          items={[
            { label: "This computer", selected: true, leadCheck: true, heading: "Environment", onSelect: () => undefined },
            // Usage is read from this computer's agent history only; the item says so instead of hiding.
            { label: "Other computers", disabled: true, shortcut: "Not in the beta" },
          ]}
        />
      ) : null}</Presence>
      <Presence>{menu ? (
        <Menu
          {...menu}
          label="Providers"
          onClose={() => setMenu(null)}
          items={[
            { label: "All providers", selected: only === null, onSelect: () => setOnly(null) },
            ...providers.map((provider) => ({
              label: nameOf(provider.engine),
              selected: only === provider.engine,
              onSelect: () => setOnly(provider.engine),
            })),
          ]}
        />
      ) : null}</Presence>
    </section>
  );
}
