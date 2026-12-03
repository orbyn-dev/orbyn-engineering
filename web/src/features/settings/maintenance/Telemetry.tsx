import { settingsLabel } from "../settingsSearch";
import { ChevronRight } from "lucide-react";
import { EnvironmentIcon } from "../EnvironmentIcon";
import { useLayoutEffect, useRef, useState } from "react";
import { api, queryPreferences, sendOtlp, updatePreferences } from "../api";
import type { JsonValue } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import type { ScopedPreferencesChange } from "../../../generated/ScopedPreferencesChange";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { Button } from "../../../ui/controls";
import { SettingGroup, SettingRow } from "../rows/SettingRow";

const SIGNALS = [
  { key: "traces_url", title: settingsLabel("maintenance-traces"), signal: "traces" },
  { key: "metrics_url", title: settingsLabel("maintenance-metrics"), signal: "metrics" },
  { key: "logs_url", title: settingsLabel("maintenance-logs"), signal: "logs" },
] as const;
type SignalKey = typeof SIGNALS[number]["key"];
type EndpointCheck = { url: string; message: string; pending: boolean; failed?: boolean };
const isHttpUrl = (url: string) => /^https?:\/\/./i.test(url);
function TelemetryEnvironmentNotice() {
  const scope = useSettingsScope();
  const info = useAsync("telemetry-environment", (signal) => api.info(signal), { keep: true });
  return <div className="setting-row">
    <p className="setting-line-desc">Choose one environment to configure its telemetry exports.</p>
    {info.error ? <ErrorState title="Couldn't load settings" failure={info.error} onRetry={info.reload} compact /> :
      <Button small tone="quiet" style={{ justifyContent: "space-between" }} disabled={!scope || !info.data} onClick={() => scope?.select(undefined)}>
        <span style={{ display: "flex", alignItems: "center", gap: 8 }}><EnvironmentIcon icon={info.data?.environment_icon} />{info.data?.environment_label ?? "Loading…"}</span>
        <ChevronRight size={14} aria-hidden />
      </Button>}
  </div>;
}

export function TelemetryGroup() {
  const scope = useSettingsScope();
  return <SettingGroup title="OpenTelemetry export">
    {scope?.error ? <ErrorState title="Couldn't load settings" failure={scope.error} onRetry={scope.reload} compact /> :
      !scope?.catalog && scope?.loading ? <Loading label="Loading settings" rows={3} /> :
      scope?.catalog?.selection.kind === "all_projects" ?
        <TelemetryForm key={JSON.stringify(scope.query)} query={scope.query} disabled={scope.loading} /> :
        <TelemetryEnvironmentNotice />}
  </SettingGroup>;
}

function endpointValue(value: JsonValue | undefined, key: SignalKey): string {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return "";
  const url = value[key];
  return typeof url === "string" ? url : "";
}

/** One local environment snapshot owns these drafts and every later response. */
function TelemetryForm({ query, disabled }: { query: ProjectScopesQuery; disabled: boolean }) {
  const preferences = useAsync(JSON.stringify(["observability", query]), (signal) =>
    queryPreferences({ scope: query, keys: ["observability"] }, signal), { keep: true });
  const pushToast = useUi((state) => state.pushToast);
  const [draft, setDraft] = useState<Partial<Record<SignalKey, string>>>({});
  const [checks, setChecks] = useState<Partial<Record<SignalKey, EndpointCheck>>>({});
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  const checkRequests = useRef(new Map<SignalKey, number>());
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  if (preferences.status === "loading") return <Loading label="Loading settings" rows={3} />;
  if (preferences.status === "error") return <ErrorState title="Couldn't load settings" failure={preferences.error} onRetry={preferences.reload} compact />;
  const snapshot = preferences.data;
  if (snapshot.catalog.selection.kind !== "all_projects") return <TelemetryEnvironmentNotice />;
  const row = snapshot.rows.find((entry) => entry.key === "observability");
  if (!row) return null;
  const saved = (key: SignalKey) => endpointValue(row.value, key);
  const value = (key: SignalKey) => draft[key] ?? saved(key);
  const changed = SIGNALS.filter(({ key }) => draft[key] !== undefined && value(key).trim() !== saved(key));
  const busy = disabled || saving || preferences.refreshing;
  const save = async () => {
    if (pending.current || busy || changed.length === 0) return;
    pending.current = true;
    setSaving(true);
    setMessage(null);
    const patch: Record<string, JsonValue> = {};
    for (const { key } of changed) patch[key] = value(key).trim();
    const mutation = {
      scope: query, membership_version: snapshot.catalog.version,
      if_match: { observability: row.revision }, edits: { observability: { op: "set", value: patch } },
    } satisfies ScopedPreferencesChange;
    try {
      const next = await updatePreferences(mutation);
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) {
        preferences.setData(next);
        setDraft({});
        setMessage("Saved. Restart the server to apply.");
      }
    } catch (error) {
      if (mounted.current) {
        const failure = toFailure(error);
        pushToast(failure.message);
        // Reconcile the read, not the write: the person's draft requires Save again.
        if (failure.status === 409) preferences.reload();
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSaving(false);
    }
  };
  const test = (key: SignalKey) => {
    const url = value(key).trim();
    if (busy || !isHttpUrl(url)) return;
    const id = (checkRequests.current.get(key) ?? 0) + 1;
    checkRequests.current.set(key, id);
    setChecks((previous) => ({ ...previous, [key]: { url, message: "Checking…", pending: true } }));
    const finish = (text: string, failed: boolean) => {
      if (mounted.current && checkRequests.current.get(key) === id) {
        setChecks((previous) => ({ ...previous, [key]: { url, message: text, pending: false, failed } }));
      }
    };
    sendOtlp(url).then(
      (result) => result.ok ? finish(`Reached, ${result.status}`, false) : finish("Couldn’t reach this address.", true),
      () => finish("Couldn’t reach this address.", true),
    );
  };
  return <form aria-label="OpenTelemetry export" onSubmit={(event) => { event.preventDefault(); void save(); }}>
    <div className="setting-row"><p className="setting-line-desc">Send traces, metrics, and logs to an OTLP HTTP receiver. Nothing leaves this computer unless an endpoint is set here. Restart the server to apply. Environment variables override these settings.</p></div>
    {SIGNALS.map((signal) => {
      const url = value(signal.key);
      const check = checks[signal.key]?.url === url.trim() ? checks[signal.key] : undefined;
      return <SettingRow key={signal.key} title={signal.title} description={check?.message}>
        <input aria-label={`${signal.title} endpoint`} type="url" pattern="[Hh][Tt][Tt][Pp][Ss]?://.*" className="set-endpoint-input" aria-invalid={check?.failed || undefined}
          title="Enter an HTTP or HTTPS endpoint, or leave empty to disable export."
          placeholder={`http://localhost:4318/v1/${signal.signal}`} value={url} disabled={busy}
          onChange={(event) => {
            const text = event.target.value;
            setDraft((previous) => {
              const next = { ...previous, [signal.key]: text };
              if (text.trim() === saved(signal.key)) delete next[signal.key];
              return next;
            });
            setMessage(null);
          }} />
        <Button small type="button" disabled={busy || !isHttpUrl(url.trim()) || check?.pending === true} onClick={() => test(signal.key)}>Test</Button>
      </SettingRow>;
    })}
    <div className="setting-line">
      <p className="setting-line-desc" role="status">{message}</p>
      <div className="form-actions">
      <Button small type="button" disabled={busy || changed.length === 0} onClick={() => { setDraft({}); setMessage(null); }}>Discard</Button>
      <Button small type="submit" disabled={busy || changed.length === 0}>{saving ? "Saving…" : "Save"}</Button>
      </div>
    </div>
  </form>;
}
