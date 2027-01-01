import { SettingsJumps } from "../nav/SettingsJumps";
import { StorageHygieneCard } from "./storage/StorageHygieneCard";
import { useCleanupSafety } from "./CleanupSafety";
import { settingsLabel } from "../settingsSearch";
import { Copy, RefreshCw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../../../ui/Dialog";
import { api, type ApiFailure, pauseServiceProcess, queryPreferences, readCleanupReport, readDiagnostics, repairDatabase, resumeServiceProcess, runCleanup, stopServiceProcess, updatePreferences } from "../api";
import type { CleanupReport, JsonValue } from "../../../api/types";
import type { ServiceProcess } from "../../../generated/ServiceProcess";
import { fullTime, mebibytes, plural, sizeWords } from "../../../lib/format";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { noUpdateChannel, useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import type { ScopedPreferencesChange } from "../../../generated/ScopedPreferencesChange";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { Collapsible } from "../../../ui/Collapsible";
import { ConfirmFacts } from "../rows/ConfirmFacts";
import { SettingsBanner, SettingsEmpty } from "../rows/SettingsBanner";
import { useConnection } from "../../../product/state/connection";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { AccountComputeStatus } from "../../account";
import { useEngineHostCrashes } from "../../enginehost";
import { useHostProcesses } from "../engineHost/HostProcesses";
import { ProblemLine, mergeProblems, problemReport } from "../engineHost/HostCrashRow";
import { LicenceLists, restoreLostFocus, SupportLegalGroup, ThisDeviceGroup, VersionCard } from "./about/AboutParts";
import { ConnectionStatusBlock } from "./ConnectionStatusBlock";
import { ServiceProcesses } from "./Processes";
import { problemTime, RecentRequestsGroup } from "./RecentRequests";
import { ResetAppGroup } from "./ResetAppGroup";
import { TelemetryGroup } from "./Telemetry";
import { UpdateTrack } from "./UpdateTrack";

type AppUpdateMode = "automatic" | "notify" | "off";
const UPDATE_MODES: { value: AppUpdateMode; label: string }[] = [
  { value: "automatic", label: "Automatic" },
  { value: "notify", label: "Check & notify" },
  { value: "off", label: "Manual" },
];
const parseUpdateMode = (value: unknown): AppUpdateMode =>
  value === "automatic" || value === "notify" || value === "off" ? value : "notify";

/** Past this, the space a repair gets back is worth a mention. */
const REPAIR_NOTICE_BYTES = 1024 ** 3;

/** The desktop shell's three reasons for refusing an update's signature (`version_binding` in app_update.rs). Any other error text stays out of the banner. */
const SIGNATURE_REASON =
  /^(The update is unsigned, so it cannot be installed\.|The update signature does not carry the version it was signed for\.|The update was signed for version .+, not the announced .+\.)$/;

const CLEANUP_SCOPE = "Cleanup applies to all projects in this environment. Worktrees follow each project’s cleanup rules.";

const RETENTION = [
  { key: "browser_artifacts_after_days", title: settingsLabel("maintenance-browser-artifacts-days"), description: "Screenshots and downloads the Browser panel saved" },
  { key: "logs_after_days", title: settingsLabel("maintenance-logs-days"), description: "Log files that are no longer written to" },
] as const;
type RetentionKey = typeof RETENTION[number]["key"] | "auto_every_days";

function CleanupGroup() {
  const scope = useSettingsScope();
  // Storage cleanup has no project/checkout form or fallback writer.
  if (scope?.error || scope?.catalog?.selection.kind !== "all_projects") return null;
  return <EnvironmentCleanup key={JSON.stringify(scope.query)} query={scope.query} disabled={scope.loading} />;
}

export function EnvironmentCleanup({ query, disabled }: { query: ProjectScopesQuery; disabled: boolean }) {
  const preferences = useAsync(JSON.stringify(["storage-cleanup", query]), (signal) =>
    queryPreferences({ scope: query, keys: ["storage_cleanup", "worktree_cleanup"] }, signal), { keep: true });
  const last = useAsync("cleanup-report", (signal) =>
    readCleanupReport(signal), { keep: true });
  const preview = useAsync(JSON.stringify(["cleanup-preview", query]), (signal) => api.storageCleanupPreview(signal), { keep: true });
  const [draft, setDraft] = useState<Partial<Record<RetentionKey, string>>>({});
  const [report, setReport] = useState<CleanupReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const safety = useCleanupSafety(confirming ? preview.data : null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  if (preferences.status === "loading") return <Loading label="Loading settings" rows={2} />;
  if (preferences.status === "error") return <ErrorState title="Couldn't load settings" failure={preferences.error} onRetry={preferences.reload} compact />;
  const snapshot = preferences.data;
  if (snapshot.catalog.selection.kind !== "all_projects") return null;
  const row = snapshot.rows.find((entry) => entry.key === "storage_cleanup");
  if (!row) return null;
  const rules = row.value !== null && typeof row.value === "object" && !Array.isArray(row.value) ? row.value : {};
  const saved = (key: RetentionKey) => typeof rules[key] === "number" ? rules[key] : null;
  const busy = disabled || saving || deleting || preferences.refreshing;
  const save = async (key: RetentionKey, value: number | null) => {
    if (pending.current || busy || value === saved(key)) return;
    pending.current = true;
    setSaving(true);
    setError(null);
    const mutation = { scope: query, membership_version: snapshot.catalog.version,
      if_match: { storage_cleanup: row.revision }, edits: { storage_cleanup: { op: "set", value: { [key]: value } } },
    } satisfies ScopedPreferencesChange;
    try {
      const next = await updatePreferences(mutation);
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) {
        preferences.setData({ ...snapshot, catalog: next.catalog,
          rows: snapshot.rows.map((previous) => next.rows.find((entry) => entry.key === previous.key) ?? previous) });
        setDraft((previous) => { const next = { ...previous }; delete next[key]; return next; });
      }
    } catch (failure) {
      if (mounted.current) {
        const problem = toFailure(failure);
        setError(problem.message);
        // Refresh the version without discarding or automatically replaying a draft.
        if (problem.status === 409) preferences.reload();
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSaving(false);
    }
  };
  const commitDays = (key: RetentionKey) => {
    const text = draft[key];
    if (busy || text === undefined) return;
    if (text.trim() === "" && saved(key) !== null) {
      // An empty field turns the rule off.
      void save(key, null);
      return;
    }
    if (text.trim() === "" || !Number.isFinite(Number(text))) {
      setDraft((previous) => { const next = { ...previous }; delete next[key]; return next; });
      return;
    }
    const days = Math.max(1, Math.min(3650, Math.round(Number(text))));
    if (days === saved(key)) {
      setDraft((previous) => { const next = { ...previous }; delete next[key]; return next; });
      return;
    }
    setDraft((previous) => ({ ...previous, [key]: String(days) }));
    void save(key, days);
  };
  const run = async () => {
    if (pending.current || busy || preview.status !== "ready" || preview.refreshing || safety.blockedNow()) return;
    pending.current = true;
    setDeleting(true);
    setError(null);
    try {
      const result = await runCleanup();
      if (mounted.current) setReport(result);
    } catch (failure) {
      if (mounted.current) setError(toFailure(failure).message);
    } finally {
      pending.current = false;
      if (mounted.current) setDeleting(false);
    }
  };
  // The environment action also evaluates explicit project worktree policies.
  // Legacy project storage_cleanup objects never participate in that policy.
  const worktrees = snapshot.rows.find((entry) => entry.key === "worktree_cleanup");
  const validAge = (value: JsonValue | undefined): number | null =>
    typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 3650 ? value : null;
  const worktreeAge = (value: JsonValue | undefined, inherited: number | null): number | null => {
    if (value === null || typeof value !== "object" || Array.isArray(value)) return inherited;
    if (value.mode === "off") return null;
    if (value.mode !== "custom") return inherited;
    const own = value.rules;
    return own !== null && typeof own === "object" && !Array.isArray(own) ? validAge(own.settled_after_days) : null;
  };
  const environmentAge = worktreeAge(worktrees?.environment.value, validAge(rules.worktree_settled_after_days));
  const hasRules = RETENTION.some(({ key }) => saved(key) !== null) || environmentAge !== null ||
    worktrees?.overrides.some((entry) => worktreeAge(entry.value, environmentAge) !== null) === true;
  const hasDraft = RETENTION.some(({ key }) => draft[key] !== undefined && draft[key] !== String(saved(key)));
  const shown = report ?? last.data ?? null;
  // The dry run says what each kind would lose and how much room it takes. Held entries are named by the rules but kept.
  const found = (kind: string) => {
    const group = preview.data?.groups.find((entry) => entry.kind === kind);
    const count = group ? Number(group.count) : 0;
    // A worktree too large to measure in full makes its size a floor, shown as "at least"; with no size known, the count stands alone.
    const floor = group !== undefined && kind === "worktree" && preview.data?.partial === true;
    const bytes = group ? Number(group.bytes) : 0;
    return { count, size: group === undefined || (floor && bytes === 0) ? null : floor ? `at least ${sizeWords(bytes)}` : sizeWords(bytes) };
  };
  const counts = { artifact: found("artifact"), log: found("log"), worktree: found("worktree") };
  return (
    <SettingGroup title="Storage & retention">
      {RETENTION.map((rule) => <SettingRow key={rule.key} title={rule.title} description={rule.description}>
        <span className="unit-field">
          <input aria-label={`${rule.title} in days`} type="number" min="1" max="3650" step="1" disabled={busy} placeholder="Off"
            value={draft[rule.key] ?? (saved(rule.key) === null ? "" : String(saved(rule.key)))}
            onChange={(event) => {
              const text = event.target.value;
              setDraft((previous) => {
                const next = { ...previous, [rule.key]: text };
                if (text === String(saved(rule.key))) delete next[rule.key];
                return next;
              });
            }}
            onBlur={() => commitDays(rule.key)}
            onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); event.currentTarget.blur(); } }} />
          <span className="t3" aria-hidden>days</span>
        </span>
      </SettingRow>)}
      <SettingRow title="Run automatically" description={`Off by default. ${CLEANUP_SCOPE}`}>
        <NativeSelect
          ariaLabel="Run automatically"
          disabled={busy}
          value={saved("auto_every_days") === null ? "" : String(saved("auto_every_days"))}
          options={[
            { value: "", label: "Off" },
            ...[1, 3, 7, 14, 30].map((days) => ({
              value: String(days),
              label: `Every ${days} ${days === 1 ? "day" : "days"}`,
            })),
          ]}
          onChange={(next) => void save("auto_every_days", next === "" ? null : Number(next))}
        />
      </SettingRow>
      <SettingRow title={settingsLabel("maintenance-run-the-rules")} description={!hasRules ? "Turn on a cleanup rule to use this." : previewLine(counts)}>
        <NativeButton size="sm" variant="danger" disabled={busy || !hasRules || hasDraft} onClick={() => { setConfirming(true); void preview.reload(); }}>{deleting ? "Deleting…" : "Delete now…"}</NativeButton>
      </SettingRow>
      {confirming ? (
        <ConfirmDialog title="Delete old files now?" confirmLabel="Delete now" tone="danger" cancelFocus onClose={() => setConfirming(false)}
          confirmDisabled={busy || preview.status !== "ready" || preview.refreshing || safety.blocked}
          onConfirm={async () => { await run(); preview.reload(); }}>
          <p>{CLEANUP_SCOPE} Deletion can’t be undone.</p>
          {preview.refreshing ? <p role="status">Checking affected paths…</p> : preview.status === "error"
            ? <p role="alert">Couldn’t refresh affected paths. <NativeButton size="sm" onClick={preview.reload}>Retry</NativeButton></p>
            : <>{safety.warning}
                <ul aria-label="Affected paths">{preview.data?.entries.filter((entry) => entry.eligible).map((entry) =>
                  <li key={entry.kind + entry.path}><code style={{ overflowWrap: "anywhere" }}>{entry.path}</code></li>)}</ul>
              </>}
          <ConfirmFacts facts={[
            ...(saved("browser_artifacts_after_days") !== null ? [{ label: `Browser artifacts older than ${saved("browser_artifacts_after_days")} days`, value: factLine(counts.artifact) }] : []),
            ...(saved("logs_after_days") !== null ? [{ label: `Rotated logs older than ${saved("logs_after_days")} days`, value: factLine(counts.log) }] : []),
            ...(counts.worktree.count > 0 ? [{ label: "Settled worktrees", value: factLine(counts.worktree) }] : []),
          ]} />
        </ConfirmDialog>
      ) : null}
      {shown ? <Collapsible summary="Last run">
        <p className="setting-line-desc">{reportLine(shown)}</p>
        {shown.entries.length > 0 ? <ul className="cleanup-report" aria-label="Cleanup report">
          {shown.entries.map((entry) => <li key={`${entry.kind}:${entry.path}`}>
            <code title={entry.path}>{entry.path.split(/[\\/]/).at(-1)}</code>
            <span>{entry.removed ? "Removed" : "Kept"}: {entry.reason}</span>
          </li>)}
        </ul> : null}
      </Collapsible> : null}
      {last.error ? <ErrorState title="Couldn't load cleanup report" failure={last.error} onRetry={last.reload} compact /> : null}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </SettingGroup>
  );
}

type Found = { count: number; size: string | null };
const factLine = ({ count, size }: Found) => (size ? `${count} · ${size}` : String(count));
/** "Would delete 3 browser artifacts (48 MB) and 1 log (2 MB)": only what the dry run finds. */
const previewLine = (counts: { artifact: Found; log: Found; worktree: Found }) => {
  const part = (found: Found, one: string, many: string) => (found.count > 0 ? `${plural(found.count, one, many)}${found.size ? ` (${found.size})` : ""}` : null);
  const parts = [part(counts.artifact, "browser artifact", "browser artifacts"), part(counts.log, "log", "logs"), part(counts.worktree, "settled worktree", "settled worktrees")]
    .filter((entry): entry is string => entry !== null);
  return parts.length === 0 ? undefined : `Would delete ${parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}` : parts[0]}`;
};

const reportLine = (report: CleanupReport) => {
  const removed = report.entries.filter((entry) => entry.removed).length;
  return `${fullTime(report.ran_at)}: ${removed} removed, ${report.entries.length - removed} kept`;
};

/** Sizes as the design writes them: whole megabytes, gigabytes with one decimal. */
const size = (bytes: number) => bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
/** A process shows under Processes only after it has run this long. */
export const LONG_RUNNING_SECONDS = 2;
const DAY_MS = 86_400_000;

function DiagnosticsGroup() {
  const info = useAsync("diagnostics", (signal) => readDiagnostics(signal), { keep: true });
  // Pause and Resume are offered only when the service names a platform that takes them: a Windows service refuses both.
  const server = useAsync("maintenance-platform", (signal) => api.info(signal));
  const offline = useConnection((state) => state.offline);
  const pushToast = useUi((state) => state.pushToast);
  const [note, setNote] = useState<string | null>(null);
  const [showProblems, setShowProblems] = useState(false);
  const [repairing, setRepairing] = useState(false);
  const [stopping, setStopping] = useState<ServiceProcess | null>(null);
  const crashes = useEngineHostCrashes(), hostProcesses = useHostProcesses();
  const [openCrash, setOpenCrash] = useState<string | null>(null);
  const run = async (action: () => Promise<unknown>, done: string, failed?: (failure: ApiFailure) => string) => {
    setNote(null);
    try {
      await action();
      setNote(done);
      info.reload();
    } catch (error) {
      const problem = toFailure(error);
      setNote(failed ? failed(problem) : problem.message);
      // A failed pause or resume may have removed or changed the row: read the list again.
      if (failed) info.reload();
    }
  };
  const togglePause = (process: ServiceProcess) => {
    const resume = process.paused_seconds !== null;
    const verb = resume ? "resume" : "pause";
    void run(
      () => (resume ? resumeServiceProcess(process.pid, process.started) : pauseServiceProcess(process.pid, process.started)),
      `${resume ? "Resumed" : "Paused"} ${process.name}.`,
      (failure) => failure.status === 404 || failure.status === 409
        ? `Couldn’t ${verb} it. That process has ended.`
        : `Couldn’t ${verb} it.${failure.message ? ` ${failure.message}` : ""}`,
    );
  };
  if (info.status === "loading" || server.status === "loading") return <SettingGroup title="Diagnostics"><Loading label="Loading diagnostics" rows={4} /></SettingGroup>;
  const data = info.data;
  if (!data) return <SettingGroup title="Diagnostics">
    <SettingsBanner tone="err">Can’t reach the Orbyn service, so there is nothing to show.</SettingsBanner>
  </SettingGroup>;
  const canPause = server.data !== null && server.data.platform !== "windows";
  // Only processes that have run longer than 2 s: a short-lived one is not something to stop, and listing it only for a
  // moment made the section flicker.
  const stoppable = data.processes.filter((process) => process.pid !== data.pid && process.running_seconds > LONG_RUNNING_SECONDS);
  const recent = mergeProblems(data.events.filter((event) => Date.now() - Date.parse(event.at) <= DAY_MS), crashes, DAY_MS);
  const memory = data.history.at(-1)?.memory_bytes;
  const facts: [string, string][] = [
    ["Service", `Running · ${data.version}`],
    ["Active", `${data.active_runs} ${data.active_runs === 1 ? "thread" : "threads"} running`],
    ["Database", size(data.database.bytes)],
    ...(memory === undefined ? [] : [["Memory", size(memory)] as [string, string]]),
  ];
  const copy = () => {
    const lines = [...facts.map(([label, value]) => `${label}: ${value}`),
      ...recent.flatMap((event) => problemReport(event, problemTime(event.at), openCrash))];
    void navigator.clipboard?.writeText(lines.join("\n")).then(() => pushToast("Report copied"), () => undefined);
  };
  return (
    <SettingGroup title="Diagnostics">
      {offline ? <SettingsBanner>You’re offline. These figures are from this computer and are still current.</SettingsBanner> : null}
      <div className="set-facts" role="group" aria-label="Service">
        <div className="set-facts-head"><b>Orbyn service</b><NativeButton size="sm" variant="ghost" icon={<Copy size={14} strokeWidth={1.5} aria-hidden />} onClick={copy}>Copy report</NativeButton></div>
        {facts.map(([label, value]) => (
          <div key={label} id={label === "Database" ? "maintenance-database" : undefined} tabIndex={label === "Database" ? -1 : undefined}>
            <span>{label}</span><b>{value}</b>
          </div>
        ))}
        <div className="set-facts-foot"><NativeButton size="sm" onClick={() => setRepairing(true)}>Repair database</NativeButton></div>
      </div>
      {repairing ? <ConfirmDialog title="Repair the database?" confirmLabel="Repair database" cancelFocus onClose={() => setRepairing(false)}
        onConfirm={async () => { await run(repairDatabase, "Database repaired"); }}>
        <p>Orbyn will check and repair its local database. Threads aren’t deleted.</p>
      </ConfirmDialog> : null}
      {recent.length === 0 ? <SettingsEmpty title="No problems">Nothing went wrong in the last 24 hours.</SettingsEmpty> : <>
        <SettingRow title="Recent problems" description={`${recent.length} in the last 24 hours`}>
          <NativeButton size="sm" aria-expanded={showProblems} onClick={() => setShowProblems(!showProblems)}>{showProblems ? "Hide" : "Show"}</NativeButton>
        </SettingRow>
        {showProblems ? <div className="set-tbl" role="table" aria-label="Recent problems">
          {recent.map((event, at) => <ProblemLine key={"id" in event ? event.id : at} row={event} time={problemTime(event.at)} open={"id" in event && openCrash === event.id} onToggle={() => setOpenCrash("id" in event && openCrash !== event.id ? event.id : null)} />)}
        </div> : null}
      </>}
      <p className="set-grp">Processes</p>
      <ServiceProcesses processes={stoppable} hosts={hostProcesses.rows} reloadHosts={hostProcesses.reload} canPause={canPause} onPause={togglePause} onStop={setStopping} />
      {stopping ? <ConfirmDialog title={`Stop ${stopping.name}?`} confirmLabel="Stop" tone="danger" cancelFocus onClose={() => setStopping(null)}
        onConfirm={async () => { await run(() => stopServiceProcess(stopping.pid), `Stopped ${stopping.name}`); }}>
        <p>It stops now. Threads that use it end their current turn.</p>
      </ConfirmDialog> : null}
      {note ? <SettingRow title="Last action"><span className="t3" style={{ fontSize: 12 }}>{note}</span></SettingRow> : null}
      <RecentRequestsGroup />
      {data.database.reclaimable_bytes >= REPAIR_NOTICE_BYTES ? (
        <p className="banner banner-warn" role="status">
          The database can give back {mebibytes(data.database.reclaimable_bytes)}. Repair it when no run is active.
        </p>
      ) : null}
    </SettingGroup>
  );
}

export function MaintenanceSection() {
  const updates = useWorkspace((state) => state.updates.data);
  const refreshUpdates = useWorkspace((state) => state.refreshUpdates);
  const unsupported = useWorkspace((state) => state.updatesUnsupported);
  const putUpdates = useWorkspace((state) => state.putUpdates);
  const settings = useAsync("server-settings", (signal) => api.settings(signal), { keep: true });
  const info = useAsync("maintenance-platform", (signal) => api.info(signal), { keep: true });
  const prefs = useAsync("system-about-update-prefs", (signal) => queryPreferences({ scope: {}, keys: ["app_update_mode", "continue_threads_after_update"] }, signal), { keep: true });
  const [licences, setLicences] = useState(false);
  const [later, setLater] = useState(false);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const offline = useConnection((state) => state.offline);
  const [updating, setUpdating] = useState(false);
  const [savingPref, setSavingPref] = useState<string | null>(null);
  const [prefError, setPrefError] = useState<string | null>(null);
  const actionPending = useRef(false);
  const mounted = useRef(true);
  const versionActionRef = useRef<HTMLButtonElement>(null);
  const viewLicencesRef = useRef<HTMLButtonElement>(null), wasLicencesOpen = useRef(false);
  const pendingLaterFocus = useRef(false);
  const pendingCheckFocus = useRef(false);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const [actionError, setActionError] = useState<string | null>(null);
  // One truth for a build that cannot check, download or install an app update: the service's
  // unconfigured flag (R32 W10 contract), an unsupported updates API, or the exact older-desktop
  // no-channel copy (R31 packaged shape). It overrides stale release/phase fields and the generic
  // check-failed banner: no channel means no check, no release manifest and no update action.
  const noChannel = unsupported || noUpdateChannel(updates);
  const failure = noChannel ? null : error ?? updates?.error ?? null;
  const app = updates?.app;
  const phase = app?.phase ?? "idle";
  const downloading = !noChannel && phase === "downloading";
  const preparing = !noChannel && phase === "preparing";
  const installing = !noChannel && phase === "installing";
  const ready = !noChannel && phase === "ready";
  const available = !noChannel && phase === "available" && !!app?.latest;
  const knownTotal = !noChannel && app?.total !== undefined && app.total !== null && Number(app.total) > 0;
  const percent = knownTotal ? Math.min(100, Math.floor((Number(app?.downloaded ?? 0) / Number(app?.total)) * 100)) : 0;
  const activeRuns = !noChannel && app?.blocked_reason === "Finish or stop active runs first.";
  const modeRow = prefs.data?.rows.find((entry) => entry.key === "app_update_mode");
  const continueRow = prefs.data?.rows.find((entry) => entry.key === "continue_threads_after_update");
  const storedMode = parseUpdateMode(modeRow?.value);
  const bgOff = settings.data?.background_update_checks === false;
  const modesOutOfSync = !noChannel && Boolean(modeRow && settings.data && ((storedMode === "off") !== bgOff));
  const effectiveMode: AppUpdateMode = bgOff ? "off" : storedMode;
  const continueAfterUpdate = continueRow?.value !== false;
  const savePref = async (key: "app_update_mode" | "continue_threads_after_update", value: AppUpdateMode | boolean) => {
    const row = key === "app_update_mode" ? modeRow : continueRow;
    if (savingPref || !prefs.data || !row || (key === "app_update_mode" && (noChannel || !settings.data))) return;
    setSavingPref(key);
    setPrefError(null);
    let updated: Awaited<ReturnType<typeof updatePreferences>> | null = null;
    try {
      updated = await updatePreferences({ scope: {}, membership_version: prefs.data.catalog.version, if_match: { [key]: row.revision }, edits: { [key]: { op: "set", value } } });
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) prefs.setData({ ...prefs.data, catalog: updated.catalog, rows: prefs.data.rows.map((prev) => updated!.rows.find((entry) => entry.key === prev.key) ?? prev) });
      if (key === "app_update_mode") {
        const savedSettings = await api.updateSettings((current) => ({ ...current, background_update_checks: value !== "off" }));
        if (mounted.current) settings.setData(savedSettings);
      }
    } catch (problem) {
      if (key === "app_update_mode" && updated) {
        const fresh = updated.rows.find((entry) => entry.key === "app_update_mode");
        if (fresh) {
          await updatePreferences({ scope: {}, membership_version: updated.catalog.version, if_match: { app_update_mode: fresh.revision }, edits: { app_update_mode: { op: "set", value: storedMode } } }).catch(() => undefined);
          useUi.getState().bumpPreferencesRevision();
        }
      }
      if (mounted.current) { setPrefError(toFailure(problem).message); prefs.reload(); settings.reload(); }
    } finally { if (mounted.current) setSavingPref(null); }
  };
  const act = async (install: boolean) => {
    if (actionPending.current || !app?.release_id || !app.can_apply || (!install && offline)) return;
    actionPending.current = true;
    setUpdating(true);
    setActionError(null);
    try {
      const request = { release_id: app.release_id, operation: app.operation ?? 0 };
      if (install) await api.applyAppUpdate(request);
      else await api.downloadAppUpdate(request);
    } catch (problem) { setActionError(toFailure(problem).message); }
    finally { actionPending.current = false; setUpdating(false); }
  };
  // Later moves the restart action to the update row. Both controls own the same in-flight request.
  const downloadedUpdate = !later && (ready || installing) && app?.latest != null ? {
    latest: app.latest,
    error: actionError,
    disabled: updating || installing || !app.can_apply,
    later: () => {
      const active = document.activeElement;
      pendingLaterFocus.current = Boolean(active && active !== document.body && active !== document.documentElement);
      setLater(true);
    },
    restart: () => void act(true),
  } : null;
  const activeTrack = settings.data?.update_track ?? app?.track;
  const trackTag = activeTrack && activeTrack !== "stable" ? ` ${activeTrack === "nightly" ? "Nightly" : "Beta"}` : "";
  // No channel never reports the track tag, a checked time or "up to date": nothing was checked.
  const currentVersion = noChannel ? (app?.current ?? "Unknown") : `${app?.current ?? "Unknown"}${trackTag}`;
  const versionDescription = noChannel ? `${currentVersion} · not checked yet`
    : ready || installing ? `${currentVersion} · ${installing ? `Installing ${app?.latest}…` : `${app?.latest} is downloaded`}`
    : available ? `${currentVersion} · ${app?.latest}${offline && updates?.checked_at ? ` was available at ${new Date(updates.checked_at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}` : " is available"}`
    : downloading || preparing ? currentVersion
    : `${currentVersion}${checking ? "" : ` · ${updates?.checked_at ? (app?.latest ? `checked ${new Date(updates.checked_at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}` : "up to date") : "not checked yet"}`}`;

  const check = async (trigger?: HTMLElement | null) => {
    if (noChannel) return;
    if (trigger && trigger.contains(document.activeElement)) pendingCheckFocus.current = true;
    setChecking(true);
    setError(null);
    try {
      putUpdates(await api.checkUpdates());
    } catch (problem) {
      setError(toFailure(problem).message);
    } finally {
      setChecking(false);
    }
  };

  useEffect(() => {
    if (!later || !pendingLaterFocus.current) return;
    pendingLaterFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      versionActionRef.current?.focus({ preventScroll: true });
    }
  }, [later]);

  useEffect(() => {
    if (checking || !pendingCheckFocus.current) return;
    pendingCheckFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      versionActionRef.current?.focus({ preventScroll: true });
    }
  }, [checking, available, ready, installing]);

  useLayoutEffect(() => { if (wasLicencesOpen.current && !licences) restoreLostFocus(viewLicencesRef.current); wasLicencesOpen.current = licences; }, [licences]);
  if (licences) return <LicenceLists onBack={() => setLicences(false)} />;
  const modeTitle = settingsLabel("maintenance-app-update-mode");
  const continueTitle = settingsLabel("maintenance-continue-after-update");

  return (
    <>
      <SettingsJumps section="maintenance" />
      <VersionCard info={info.data} update={downloadedUpdate} />
      <SettingGroup title="App updates" dataUpdateState={noChannel ? "unavailable" : "configured"}>
        {!noChannel && offline && !available ? <SettingsBanner>You’re offline. Updates are checked when you’re back.</SettingsBanner> : null}
        {!noChannel && failure ? <SettingsBanner tone="err" actions={<NativeButton size="sm" icon={<RefreshCw size={14} strokeWidth={1.5} aria-hidden />} disabled={checking} onClick={(event) => void check(event.currentTarget)}>Retry</NativeButton>}>
          Couldn’t check for updates. {failure}
        </SettingsBanner> : null}
        {!noChannel && available && offline ? <SettingsBanner>You’re offline. Connect to download the update.</SettingsBanner> : null}
        {!noChannel && activeRuns && (available || ready) ? <SettingsBanner>{
          ready ? "Wait for active runs to finish before installing the update."
            : !offline && app?.can_apply ? "You can download this update now. Wait for active runs to finish before installing it."
            : "Wait for active runs to finish before downloading and installing the update."
        }</SettingsBanner> : null}
        {!noChannel && app?.update_error ? <SettingsBanner tone="err">
          <span>{!app.failed_phase ? app.update_error : app.failed_phase === "installing" ? `Couldn’t install ${app.failed_version ?? app.latest}. Try again.` : `Couldn’t download ${app.failed_version ?? app.latest}. Try again.`}</span>
          {app.failed_phase && SIGNATURE_REASON.test(app.update_error) ? <><br /><span>{app.update_error}</span></> : null}
        </SettingsBanner> : null}
        {!noChannel && !downloadedUpdate && actionError ? <SettingsBanner tone="err">{actionError}</SettingsBanner> : null}
        {prefError ? <SettingsBanner tone="err">{prefError}</SettingsBanner> : null}
        <SettingRow title={modeTitle} settingId="maintenance-app-update-mode" description={noChannel ? undefined : {
          automatic: "Orbyn installs updates when idle.",
          notify: "Orbyn checks in the background and waits for you to install updates.",
          off: "Choose Check for updates to look for a new version.",
        }[effectiveMode]}>
          <Segmented<AppUpdateMode> label={modeTitle} value={effectiveMode}
            options={UPDATE_MODES.map((option) => ({ ...option, disabled: noChannel || savingPref !== null || !modeRow || !settings.data }))}
            onChange={(next) => void savePref("app_update_mode", next)} />
        </SettingRow>
        {modesOutOfSync ? <p className="set-muted" role="note">Update settings are out of sync; pick a mode to save both.</p> : null}
        <SettingRow title="Version" settingId="maintenance-check-for-updates" description={versionDescription}>
          {noChannel ? <NativeButton size="sm" disabled>Check for updates</NativeButton>
            : downloading || preparing ? <span className="set-checking" role="status">
            {preparing ? `Preparing ${app?.latest}…` : `Downloading ${app?.latest}…`}
            {downloading && knownTotal ? <>
              <span className="set-prog" role="progressbar" aria-label="Download progress" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}><i style={{ width: `${percent}%` }} /></span>
              <span className="set-pct">{percent}%</span>
            </> : <i className="set-update-spinner spin" aria-hidden />}
          </span>
            : ready || installing ? (downloadedUpdate ? <span className="set-checking" role="status">{installing ? <><i className="set-update-spinner spin" aria-hidden />Installing {app?.latest}…</> : "Update downloaded"}</span>
              : <><span className="sr-only" role="status">{installing ? `Installing ${app?.latest}…` : "Update downloaded"}</span>{installing ? <i className="set-update-spinner spin" aria-hidden /> : null}<NativeButton ref={versionActionRef} variant="primary" size="sm" disabled={updating || installing || !app?.can_apply} onClick={() => void act(true)}>Restart to update</NativeButton></>)
            : available ? <NativeButton ref={versionActionRef} size="sm" disabled={updating || offline || !app?.can_apply} onClick={() => void act(false)}>{app?.failed_phase === "downloading" ? "Retry download" : "Download update"}</NativeButton>
            : checking ? <span className="set-checking" role="status"><i className="set-update-spinner spin" aria-hidden />Checking…</span>
            : <NativeButton ref={versionActionRef} size="sm" disabled={offline} onClick={(event) => void check(event.currentTarget)}>Check for updates</NativeButton>}
        </SettingRow>
        {noChannel ? <p className="set-muted" data-update-note="no-channel" role="note">This build has no update channel.</p> : null}
        <UpdateTrack
          app={app}
          settings={settings.data ?? undefined}
          infoChannel={info.data?.channel}
          offline={offline}
          checking={checking}
          onSettingsSaved={settings.setData}
          onRefreshUpdates={refreshUpdates}
          onCheckNow={() => void check()}
          noChannel={noChannel}
        />
        <SettingRow title={continueTitle} settingId="maintenance-continue-after-update" description="Resume interrupted threads after an update">
          <ToggleSwitch checked={continueAfterUpdate} disabled={savingPref === "continue_threads_after_update" || !continueRow} label={continueTitle} hideLabel onChange={(on) => void savePref("continue_threads_after_update", on)} />
        </SettingRow>
      </SettingGroup>
      <StorageHygieneCard />
      <CleanupGroup />
      <AdvancedGroup id="maintenance-diagnostics" label="Service & diagnostics" summary="Service status, connections, recent problems, processes, requests, and Compute">
        <DiagnosticsGroup />
        <ConnectionStatusBlock />
        <AccountComputeStatus />
      </AdvancedGroup>
      <AdvancedGroup id="maintenance-telemetry" label="OpenTelemetry export" summary="Choose where to send traces, metrics and logs">
        <TelemetryGroup />
      </AdvancedGroup>
      <AdvancedGroup id="maintenance-this-device" label="This device" summary="Default theme and environment icon published to remote viewers">
        <ThisDeviceGroup />
      </AdvancedGroup>
      <SupportLegalGroup onOpenLicences={() => setLicences(true)} viewLicencesRef={viewLicencesRef} />
      <ResetAppGroup />
    </>
  );
}
