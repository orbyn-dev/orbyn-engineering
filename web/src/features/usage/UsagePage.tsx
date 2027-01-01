import { ChevronDown } from "lucide-react";
import "./usage.css";
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { tabKeys } from "../../ui/tabKeys";
import { api } from "./api";
import { useCommand } from "../../product/shell/shortcuts";
import { useWaited } from "../../lib/motion";
import { readJson, writeJson } from "../../lib/storage";
import { under } from "../../lib/dataRefresh";
import { isAbortError, useAsync } from "../../lib/useAsync";
import { useWorkspace } from "../../product/state/workspace";
import { NativeButton } from "../../ui/native";
import { Menu } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { PageBar } from "../../product/ui/PageBar";
import { ErrorState, Loading } from "../../product/ui/states";
import { useUsageReport } from "./useUsageReport";
import { useUsageScan } from "./useUsageScan";
import { USAGE_PERIODS, USAGE_PREFS_KEY, defaultProviderLabel, formatOsLabel, orderedProviderIds, type UsageDays, type UsageMetric } from "./usageModel";
import { UsageBudgetEditor } from "./budgets/UsageBudgetEditor";
import { UsageAccounts, UsageView } from "./UsageView";
import { UsageAgents } from "./agents/UsageAgents";
import { UsageBilling } from "./UsageBilling";
import { UsageCostDetails } from "./UsageCostDetails";
import { UsageSessions } from "./UsageSessions";
import { UsageTokensOverview } from "./UsageTokensOverview";
import { Segment } from "./UsageParts";
import { useUsageRequests } from "./useUsageRequests";
import { useUsageSessions } from "./useUsageSessions";
import { useUsageAgents } from "./agents/useUsageAgents";
import { formatClock } from "./usageReadings";
import { ScanLine, foundEngines, isStale } from "./UsageEnv";
import { LIMITS_WAIT_MS, LimitsAsking, LimitsView, isAskingMeteredEngine } from "./UsageLimits";
import { engineLimitsKey, limitsRefreshOn, readLimits } from "../../lib/limitsStore";
import { useLimitsChecked } from "../../lib/limitsChecked";
import { LimitsAge, LimitsFailure, LimitsRefresh } from "../../product/ui/LimitsChecked";

const PREFS_KEY = USAGE_PREFS_KEY;

/** Set once a usage report has loaded, so only the first visit says the history is being read. */
const SEEN_KEY = "orbyn.usage.seen.v1";

const TABS: { id: UsageMetric; label: string }[] = [
  { id: "tokens", label: "Tokens" },
  { id: "cost", label: "Cost" },
  { id: "limits", label: "Limits" },
  { id: "billing", label: "Account billing" },
  { id: "session", label: "Sessions" },
];

/** What agents used, by day, provider and model, and the limits that matter most. */
export function UsagePage() {
  const saved = readJson<{ days?: UsageDays; metric?: UsageMetric; device?: string }>(PREFS_KEY);
  const [days, setDays] = useState<UsageDays>(saved?.days ?? 30);
  const [metric, setMetric] = useState<UsageMetric>(saved?.metric ?? "tokens");
  const [device, setDevice] = useState<string>(saved?.device ?? "all");
  const [only, setOnly] = useState<string | null>(null);
  const tabsId = useId();
  const tabsRef = useRef<HTMLDivElement>(null);
  const limitsPanelRef = useRef<HTMLDivElement>(null);
  const metricRef = useRef(metric);
  metricRef.current = metric;
  const mountedRef = useRef(true);
  const limitsSeqRef = useRef(0);
  const retryOverviewAbortRef = useRef<AbortController | null>(null);
  const pendingRetryFocusRef = useRef<string | null>(null);
  const [retryFocusNonce, setRetryFocusNonce] = useState(0);
  const [retryAlert, setRetryAlert] = useState<{ message: string; refreshable: boolean } | null>(null);
  const [tabsScrollRight, setTabsScrollRight] = useState(false);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [envMenu, setEnvMenu] = useState<{ x: number; y: number } | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const engines = useWorkspace((state) => state.engines.data);
  const nameOf = (id: string) => engines?.find((engine) => engine.id === id)?.name ?? defaultProviderLabel(id);

  const usage = useUsageReport(days, device);
  const scanProgress = useUsageScan(usage.pending && usage.data !== null);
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
    writeJson(PREFS_KEY, { days, metric, device });
  }, [days, metric, device]);

  const updateTabsScroll = useCallback(() => {
    const el = tabsRef.current;
    if (!el) {
      setTabsScrollRight(false);
      return;
    }
    setTabsScrollRight(el.scrollWidth - el.clientWidth - el.scrollLeft > 2);
  }, []);

  useEffect(() => {
    const el = tabsRef.current;
    if (!el) return;
    el.querySelector<HTMLElement>('[aria-selected="true"]')?.scrollIntoView?.({ inline: "nearest", block: "nearest" });
    updateTabsScroll();
  }, [metric, updateTabsScroll]);

  useEffect(() => {
    const el = tabsRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateTabsScroll);
    observer.observe(el);
    updateTabsScroll();
    return () => observer.disconnect();
  }, [updateTabsScroll]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.target instanceof HTMLElement && event.target.closest("input, textarea, select, [contenteditable='true'], [role='menu'], [role='dialog']")) return;
      const next = { c: "cost", t: "tokens", l: "limits", a: "billing" }[event.key.toLowerCase()] as UsageMetric | undefined;
      const chosen = event.key.toLowerCase() === "s" ? "session" : next;
      if (chosen) setMetric(chosen);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  useCommand("usage.period.day", () => setDays(1));
  useCommand("usage.period.week", () => setDays(7));
  useCommand("usage.period.month", () => setDays(30));
  useCommand("usage.period.quarter", () => setDays(90));
  useCommand("usage.tokens", () => setMetric("tokens"));
  useCommand("usage.cost", () => setMetric("cost"));
  useCommand("usage.limits", () => setMetric("limits"));

  const refresh = async () => {
    if (metric !== "limits") { await usage.refresh(); return; }
    limitsSeqRef.current += 1;
    retryOverviewAbortRef.current?.abort();
    retryOverviewAbortRef.current = null;
    setRetryAlert(null);
    setRefreshing(true);
    try { await limits.reloadNow(); } finally { setRefreshing(false); }
  };

  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; retryOverviewAbortRef.current?.abort(); retryOverviewAbortRef.current = null; };
  }, []);

  useEffect(() => {
    if (metric === "limits") return;
    limitsSeqRef.current += 1;
    retryOverviewAbortRef.current?.abort();
    retryOverviewAbortRef.current = null;
    pendingRetryFocusRef.current = null;
    setRetryAlert(null);
  }, [metric]);

  useLayoutEffect(() => {
    const engine = pendingRetryFocusRef.current;
    if (!engine || metric !== "limits") return;
    pendingRetryFocusRef.current = null;
    const active = document.activeElement;
    if (active instanceof HTMLElement && (active.dataset.limitRetry === engine || active.dataset.limitCheck === engine)) return;
    if (active && active !== document.body && active !== document.documentElement) return;
    const panel = limitsPanelRef.current;
    const checkBtn = panel ? Array.from(panel.querySelectorAll<HTMLElement>("button[data-limit-check]")).find((el) => el.dataset.limitCheck === engine) : undefined;
    if (checkBtn) { checkBtn.focus(); return; }
    const retryBtn = panel ? Array.from(panel.querySelectorAll<HTMLElement>("button[data-limit-retry]")).find((el) => el.dataset.limitRetry === engine) : undefined;
    if (retryBtn) { retryBtn.focus(); return; }
    const heading = panel ? Array.from(panel.querySelectorAll<HTMLElement>("section[data-limit-engine]")).find((el) => el.dataset.limitEngine === engine)?.querySelector<HTMLElement>("h2") : undefined;
    if (heading) { heading.focus(); return; }
    document.getElementById(`${tabsId}-limits`)?.focus();
  }, [retryFocusNonce, limits.data, metric, tabsId]);

  // Asks one engine and shows what the page now holds; the other engines are not asked. The read goes through the
  // shared store, so the composer panel and the details row showing the same engine answer from it too.
  const retry = async (engine: string) => {
    const seq = ++limitsSeqRef.current;
    setRetryAlert(null);
    let engineFailed = false;
    try {
      await readLimits(engineLimitsKey(engine), (force) => api.engineLimits(engine, force), { force: true });
    } catch { engineFailed = true; }
    if (!mountedRef.current || metricRef.current !== "limits" || seq !== limitsSeqRef.current) return;
    retryOverviewAbortRef.current?.abort();
    const controller = new AbortController();
    retryOverviewAbortRef.current = controller;
    try {
      const overview = await api.limits(false, controller.signal);
      if (controller.signal.aborted || !mountedRef.current || metricRef.current !== "limits" || seq !== limitsSeqRef.current) return;
      if (retryOverviewAbortRef.current === controller) retryOverviewAbortRef.current = null;
      void readLimits("overview", () => Promise.resolve(overview), { force: true });
      const active = document.activeElement;
      if (active instanceof HTMLElement && active.dataset.limitRetry === engine) {
        pendingRetryFocusRef.current = engine;
        setRetryFocusNonce((n) => n + 1);
      }
      limits.setData(overview);
      if (engineFailed) setRetryAlert({ message: `Couldn\u2019t check ${nameOf(engine)} limits.`, refreshable: false });
    } catch (error) {
      if (controller.signal.aborted || isAbortError(error) || !mountedRef.current || metricRef.current !== "limits" || seq !== limitsSeqRef.current) return;
      if (retryOverviewAbortRef.current === controller) retryOverviewAbortRef.current = null;
      if (limits.data) {
        const ageText = checked.label?.startsWith("Checked ") ? ` Showing the answer from ${checked.label.slice("Checked ".length)}.` : "";
        setRetryAlert({ message: `Couldn\u2019t check limits.${ageText}`, refreshable: true });
      } else void limits.reload();
    }
  };
  const check = async () => {
    const active = document.activeElement;
    const checkEngine = active instanceof HTMLElement ? active.dataset.limitCheck : undefined;
    const pending = Promise.all([useWorkspace.getState().refreshEngines(), refresh()]);
    const seq = limitsSeqRef.current;
    await pending;
    if (!checkEngine || !mountedRef.current || metricRef.current !== "limits" || seq !== limitsSeqRef.current) return;
    pendingRetryFocusRef.current = checkEngine;
    setRetryFocusNonce((n) => n + 1);
  };

  const now = Date.now();
  const stale = usage.data !== null && isStale(usage.data, now);
  const devices = usage.data?.devices ?? [];
  const peers = devices.filter((entry) => !entry.is_self);
  const selfDevice = devices.find((entry) => entry.is_self);
  const activePeer = peers.find((entry) => entry.device_id === device);
  const envLabel = activePeer
    ? activePeer.device_name
    : device === "local" || (selfDevice !== undefined && device === selfDevice.device_id) || peers.length === 0
      ? "This computer"
      : "All computers";
  const activeIds = new Set(foundEngines(usage.data).map((entry) => entry.engine));
  const providerIds = orderedProviderIds(usage.data?.engines ?? []);
  const localScope = device === "all" || device === "local" || (selfDevice !== undefined && device === selfDevice.device_id);
  const requests = useUsageRequests(localScope, days, usage.pending);
  const sessions = useUsageSessions(localScope && metric === "session", days, usage.pending);
  const agents = useUsageAgents(localScope && metric === "tokens", days, only, usage.pending);

  return (
    <section className="usage-page" aria-label="Usage">
      <PageBar
        actions={
          metric === "limits" ? (
            <>
              <LimitsAge checked={checked} />
              <LimitsRefresh checked={checked} busy={refreshing} onRefresh={() => void refresh()} />
            </>
          ) : undefined
        }
      >
        <h1 tabIndex={-1} data-page-title>
          Usage
        </h1>
      </PageBar>
      <div
        ref={tabsRef}
        className="usage-tabs"
        role="tablist"
        aria-label="Usage readings"
        data-scroll-right={tabsScrollRight ? "true" : undefined}
        onScroll={updateTabsScroll}
        onKeyDown={(event) => tabKeys(event, (at) => { const tab = TABS[at]; if (tab) setMetric(tab.id); })}
      >
        {TABS.map((tab) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            id={`${tabsId}-${tab.id}`}
            aria-controls={`${tabsId}-panel`}
            aria-selected={metric === tab.id}
            tabIndex={metric === tab.id ? 0 : -1}
            onClick={() => setMetric(tab.id)}
          >
            {tab.label}
          </button>
        ))}
      </div>
      {metric === "limits" || metric === "session" ? null : (
        <div className="usage-filters">
          <button
            type="button"
            className="usage-picker usage-env"
            aria-haspopup="menu"
            aria-label={`Environment: ${envLabel}`}
            aria-expanded={envMenu !== null}
            title={envLabel}
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setEnvMenu({ x: rect.left, y: rect.bottom + 4 });
            }}
          >
            {envLabel}
            <ChevronDown size={14} strokeWidth={1.5} aria-hidden />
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
            aria-expanded={menu !== null}
            aria-haspopup="menu"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setMenu({ x: rect.left, y: rect.bottom + 4 });
            }}
          >
            {only ? nameOf(only) : "All providers"}
            <ChevronDown size={14} strokeWidth={1.5} aria-hidden />
          </button>
        </div>
      )}
      <div ref={limitsPanelRef} className="usage-scroll" role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${metric}`}>
        {metric === "limits" ? (
          limits.status === "error" && !limits.data ? (
            <ErrorState title="Couldn't load limits" failure={limits.error} onRetry={limits.reload} />
          ) : limits.status !== "loading" && limits.data ? (
            <>
              <LimitsFailure
                checked={retryAlert?.refreshable && !checked.failure ? { ...checked, failed: true, failure: retryAlert.message } : checked}
                onRetry={() => void refresh()}
              />
              {retryAlert && !retryAlert.refreshable && !checked.failure ? (
                <div className="limits-failure" role="alert"><span>{retryAlert.message}</span></div>
              ) : null}
              <LimitsView data={limits.data} nameOf={nameOf} engines={engines} onCheck={() => void check()} onRetry={(engine) => void retry(engine)} />
            </>
          ) : limitsSlow ? (
            <div className="usage-body">
              <p className="usage-note" role="status">
                Limits didn{"\u2019"}t answer in time.{" "}
                <NativeButton size="sm" variant="secondary" onClick={limits.reload}>Try again</NativeButton>
              </p>
            </div>
          ) : limitsChecking && engines?.some(isAskingMeteredEngine) ? (
            // Metered engines are asked through their CLI/session route: show neutral loading placeholders until resolution.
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
            {usage.data ? (
              <ScanLine
                report={usage.data}
                stale={stale}
                now={now}
                pending={usage.pending}
                progress={scanProgress}
                selectedDevice={device}
                devices={devices}
                nameOf={nameOf}
                onScan={() => void usage.refresh()}
              />
            ) : null}
            {usage.error ? (
              <>
                {usage.data ? (
                  <div className="usage-callout usage-callout-alert" role="alert">
                    <b>Some sources didn’t answer</b>
                    <p>
                      Measured tokens below are from the last good read at {formatClock(usage.data.scanned_at)}.{" "}
                      {usage.error.message} No value is replaced by zero.{" "}
                      <button type="button" className="usage-tab-link" onClick={() => void usage.refresh()}>
                        Retry
                      </button>
                    </p>
                  </div>
                ) : (
                  <ErrorState title="Couldn't load usage" failure={usage.error} onRetry={usage.reload} />
                )}
                {usage.error.status === 404 && device !== "all" ? (
                  <div className="usage-body">
                    <p className="usage-note" role="status">
                      That computer is no longer available.{" "}
                      <NativeButton size="sm" variant="secondary" onClick={() => setDevice("all")}>
                        Show all computers
                      </NativeButton>
                    </p>
                  </div>
                ) : null}
              </>
            ) : null}
            <div aria-busy={usage.pending}>
              {usage.data ? (
                <div className="usage-data" data-reveal={revealed || undefined}>
                  {metric === "billing" ? (
                    <UsageBilling report={usage.data} days={days} only={only} now={now} nameOf={nameOf} />
                  ) : metric === "session" ? (
                    <UsageSessions
                      page={sessions.data}
                      pending={sessions.pending}
                      error={sessions.error}
                      days={days}
                      only={only}
                      now={now}
                      nameOf={nameOf}
                      local={localScope}
                      onTab={setMetric}
                      onRetry={() => void sessions.reload()}
                    />
                  ) : (
                    <>
                      <UsageBudgetEditor engines={usage.data.engines} days={days} />
                      {metric === "cost" ? (
                        <UsageCostDetails
                          report={usage.data}
                          requests={requests.data}
                          loadingMore={requests.loadingMore}
                          requestsError={requests.error}
                          requestsErrorSource={requests.errorSource}
                          only={only}
                          nameOf={nameOf}
                          loadMore={() => void requests.loadMore()}
                        />
                      ) : (
                        <UsageTokensOverview
                          report={usage.data}
                          requests={requests.data}
                          days={days}
                          only={only}
                          now={now}
                          nameOf={nameOf}
                          onSelectTab={setMetric}
                        />
                      )}
                      <UsageView
                        report={usage.data}
                        metric={metric}
                        days={days}
                        only={only}
                        selectedDevice={device}
                        now={now}
                        nameOf={nameOf}
                        embedded
                        onSaved={() => void usage.reload()}
                        onSelectDevice={setDevice}
                        onSelectProvider={setOnly}
                      />
                      {metric === "tokens" ? (
                        <>
                          <UsageAccounts report={usage.data} only={only} nameOf={nameOf} />
                          <UsageAgents
                            page={agents.data}
                            pending={agents.pending}
                            error={agents.error}
                            local={localScope}
                            only={only}
                            nameOf={nameOf}
                            onRetry={agents.reload}
                          />
                        </>
                      ) : null}
                    </>
                  )}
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
          items={
            peers.length > 0
              ? [
                  {
                    label: "All computers",
                    selected: device === "all",
                    leadCheck: true,
                    heading: "Environment",
                    shortcut: `${devices.length} PCs`,
                    onSelect: () => setDevice("all"),
                  },
                  {
                    label: "This computer",
                    selected: device === "local",
                    leadCheck: true,
                    shortcut: selfDevice ? formatOsLabel(selfDevice.os) : undefined,
                    onSelect: () => setDevice("local"),
                  },
                  ...peers.map((peer, index) => ({
                    label: peer.device_name,
                    selected: device === peer.device_id,
                    leadCheck: true,
                    ...(index === 0 ? { heading: "Synced computers" } : {}),
                    shortcut: formatOsLabel(peer.os),
                    onSelect: () => setDevice(peer.device_id),
                  })),
                ]
              : [
                  { label: "This computer", selected: true, leadCheck: true, heading: "Environment", onSelect: () => setDevice("local") },
                  { label: "No other computers synced", disabled: true, shortcut: "Relay ready" },
                ]
          }
        />
      ) : null}</Presence>
      <Presence>{menu ? (
        <Menu
          {...menu}
          label="Providers"
          onClose={() => setMenu(null)}
          items={[
            { label: "All providers", selected: only === null, onSelect: () => setOnly(null) },
            ...providerIds.map((id) => ({
              label: nameOf(id),
              selected: only === id,
              shortcut: activeIds.has(id) ? undefined : "No activity",
              onSelect: () => setOnly(id),
            })),
          ]}
        />
      ) : null}</Presence>
    </section>
  );
}