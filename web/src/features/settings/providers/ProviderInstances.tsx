import { useEffect, useRef, useState } from "react";
import { api, ApiFailure, queryPreferences, updatePreferences } from "../api";
import type { EngineStatus, JsonValue } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { Dialog } from "../../../ui/Dialog";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { clearProviderDraft, useDraftValue } from "./workspace/state/providerDrafts";
import { Callout } from "./workspace/providerReadinessUi";
import {
  accentColor,
  formatArgs,
  INSTANCE_COLORS,
  newInstanceId,
  parseArgs,
  patchInstance,
  readInstance,
  validAuthMethod,
  validBaseUrl,
  validCompactWindow,
  validGcpLocation,
  validGcpProject,
  validInstanceId,
  validServerUrl,
  type ProviderInstanceRecord,
} from "./providerInstanceData";
import {
  envRowsToRecord,
  envRowsValid,
  InstanceEnvSection,
  recordToEnvRows,
  type EnvPair,
} from "./instances/InstanceEnvSection";
import { InstanceProjectsSection } from "./instances/InstanceProjectsSection";
import { InstanceProviderFields } from "./instances/InstanceProviderFields";
import { InstanceSecretsSection } from "./instances/InstanceSecretsSection";
import "../ProviderInstances.css";

export interface InstanceStore {
  raw: JsonValue[];
  instances: ProviderInstanceRecord[];
  /** Writes are blocked while loading, saving, conflicted or when the saved list is ambiguous. */
  disabled: boolean;
  /** A failure from a change with no dialog of its own, such as the In use switch. */
  error: string | null;
  conflict: boolean;
  /** Revision of the saved list, for writes that must not overwrite a concurrent change. */
  revision?: string | null;
  /** Saves the whole list; resolves to null, or the reason it was refused. */
  save(next: JsonValue[]): Promise<string | null>;
  reload(): void;
}

/** The saved provider instances, written with the environment's compare-and-set. */
export function useProviderInstances(): InstanceStore {
  const scope = useSettingsScope();
  const preferences = useAsync("provider-instances", (signal) => queryPreferences({ scope: {}, keys: ["provider_instances"] }, signal), { keep: true });
  const [busy, setBusy] = useState(false), [error, setError] = useState<string | null>(null), [conflict, setConflict] = useState(false);
  const pending = useRef(false), mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const refresh = useWorkspace((state) => state.refreshEngines);
  const row = preferences.data?.rows.find((entry) => entry.key === "provider_instances");
  const raw = Array.isArray(row?.value) ? row.value : [];
  const instances = raw.flatMap((value) => { const parsed = readInstance(value); return parsed ? [parsed] : []; });
  const unavailable = scope !== null && (scope.loading || scope.error !== null || !scope.catalog || scope.catalog.selection.kind === "unavailable");
  const ambiguous = new Set(instances.map((instance) => instance.id)).size !== instances.length;
  const disabled = ambiguous || busy || conflict || unavailable || preferences.status !== "ready" || preferences.refreshing || !row || !Array.isArray(row.value);
  const save = async (next: JsonValue[]): Promise<string | null> => {
    if (pending.current || disabled || !row || !preferences.data) return "Provider settings aren't ready yet.";
    pending.current = true; setBusy(true); setError(null);
    try {
      const changed = await updatePreferences({ scope: {}, membership_version: preferences.data.catalog.version,
        if_match: { provider_instances: row.revision }, edits: { provider_instances: { op: "set", value: next } } });
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) preferences.setData(changed);
      void refresh();
      return null;
    } catch (failure) {
      const reason = toFailure(failure);
      if (mounted.current && reason.status === 409) setConflict(true);
      return reason.message;
    } finally { pending.current = false; if (mounted.current) setBusy(false); }
  };
  return {
    raw, instances, disabled, conflict,
    revision: row?.revision ?? null,
    error: error ?? preferences.error?.message ?? null,
    save,
    reload() { setConflict(false); setError(null); preferences.reload(); },
  };
}

/** A path that names a file itself. Anything else is a bare name the engines find on PATH. */
const absolutePath = (path: string) => path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\");

/**
 * What running the typed program with `--version` shows: its version, or why it won't run.
 * It runs only when asked (on leaving the field), never while typing, and it is advice:
 * only a missing absolute path blocks Save.
 */
function useProgramCheck(program: string): { found: string | null; problem: string | null; blocks: boolean; run(): void } {
  const [result, setResult] = useState<{ program: string; found: string | null; problem: string | null; blocks: boolean } | null>(null);
  const path = program.trim();
  const latest = useRef(path);
  latest.current = path;
  const run = () => {
    if (path === "") return;
    api.probeBinary(path).then(
      (probe) => {
        if (latest.current !== path) return;
        setResult(probe.exists
          ? { program: path, found: probe.version ? `Found. Version ${probe.version}.` : probe.problem ? null : "Found.", problem: probe.problem, blocks: false }
          : { program: path, found: null, problem: probe.problem ?? "No file at this path.", blocks: absolutePath(path) });
      },
      // A check that could not run says nothing about the program; saving stays possible.
      () => { if (latest.current === path) setResult(null); },
    );
  };
  const shown = result && result.program === path ? result : { found: null, problem: null, blocks: false };
  return { ...shown, run };
}

const requiredProgram = (driver: string) => driver === "_local_acp";

const sameStringList = (a: readonly string[], b: readonly string[]) =>
  a.length === b.length && a.every((item, i) => item === b[i]);

const sameEnvRows = (a: readonly EnvPair[], b: readonly EnvPair[]) =>
  a.length === b.length && a.every((row, i) => row.key === b[i]?.key && row.value === b[i]?.value);

/** The dialog for one instance: its name, colour, binary, arguments, environment, secrets, project scope, and provider fields. */
export function InstanceEditor({ store, engines, instance, create, onClose, onSaved }: {
  store: InstanceStore;
  /** Provider drivers, to know which settings the instance has. */
  engines: EngineStatus[];
  instance: ProviderInstanceRecord;
  /** Adds a new instance instead of changing a saved one. */
  create?: { program: string; title: string };
  onClose(): void;
  onSaved?(instance: ProviderInstanceRecord): void;
}) {
  const driver = engines.find((engine) => engine.id === instance.driver);
  const local = instance.driver === "_local_acp";
  const isNative = driver?.tier === "native";
  const claudeDriver = instance.driver === "claude";
  const first = {
    name: instance.name ?? "",
    accent: instance.accent ?? "",
    program: instance.program ?? create?.program ?? "",
    compact: instance.auto_compact_window ?? "",
    configDir: instance.config_dir ?? "",
    baseUrl: instance.base_url ?? "",
    args: formatArgs(instance.args ?? []),
    launchArgs: formatArgs(instance.launch_args ?? []),
    serverUrl: instance.server_url ?? "",
    authMethod: instance.auth_method ?? "",
    gcpProject: instance.gcp_project ?? "",
    gcpLocation: instance.gcp_location ?? "",
    envRows: recordToEnvRows(instance.environment),
    projects: instance.projects ?? [],
  };
  // An unsent edit to an account's binding or endpoint survives readiness Recheck, Recheck all, model refresh and window
  // refocus; Cancel/Close (or a successful save) discards the draft.
  const draftSlot = create ? `instance-draft:new:${instance.driver}:${create.title}` : `instance-draft:${instance.id}`;
  const [draft, setDraft] = useDraftValue<typeof first>(draftSlot, first);
  const close = () => { clearProviderDraft(draftSlot); onClose(); };
  const [reason, setReason] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [secretKeys, setSecretKeys] = useState<string[]>([]);
  const [savedAliases, setSavedAliases] = useState<string[] | null>(null);
  const [binding, setBinding] = useState<{ oldEndpoint: string; newEndpoint: string; oldHost: string; newHost: string; aliases: string[] } | null>(null);
  // Saving an endpoint edit waits for the binding read: a credential must never move before Orbyn knows its aliases.
  // A failed binding read keeps Save blocked (never an empty alias list) and offers an honest retry.
  const [bindingLoaded, setBindingLoaded] = useState(false);
  const [bindingError, setBindingError] = useState<string | null>(null);
  const [bindingAttempt, setBindingAttempt] = useState(0);
  useEffect(() => {
    if (create) return;
    const controller = new AbortController();
    setBindingLoaded(false);
    setBindingError(null);
    api.instanceSecretKeys(instance.id, controller.signal).then(
      (answer) => { if (!controller.signal.aborted) setSecretKeys(answer.keys); },
      () => { if (!controller.signal.aborted) setSecretKeys([]); },
    );
    // The binding lists every saved credential alias, including a Claude router token; it is authoritative.
    api.providerInstanceBinding(instance.id, controller.signal).then(
      (answer) => { if (!controller.signal.aborted) { setSavedAliases(answer.saved_credential_aliases); setBindingError(null); setBindingLoaded(true); } },
      (cause) => {
        if (controller.signal.aborted) return;
        setSavedAliases(null);
        setBindingLoaded(false);
        setBindingError(toFailure(cause).message || "Couldn’t read the saved credential binding.");
      },
    );
    return () => controller.abort();
  }, [create, instance.id, bindingAttempt]);
  const set = (patch: Partial<typeof first>) => { setDraft({ ...draft, ...patch }); setReason(null); };
  const changed = create
    ? true
    : first.name !== draft.name
      || first.accent !== draft.accent
      || first.program !== draft.program
      || first.compact !== draft.compact
      || first.configDir !== draft.configDir
      || first.baseUrl !== draft.baseUrl
      || first.args !== draft.args
      || first.launchArgs !== draft.launchArgs
      || first.serverUrl !== draft.serverUrl
      || first.authMethod !== draft.authMethod
      || first.gcpProject !== draft.gcpProject
      || first.gcpLocation !== draft.gcpLocation
      || !sameEnvRows(first.envRows, draft.envRows)
      || !sameStringList(first.projects, draft.projects);
  const compactOk = validCompactWindow(draft.compact.trim());
  const baseUrlOk = !claudeDriver || validBaseUrl(draft.baseUrl.trim());
  const envOk = envRowsValid(draft.envRows);
  const providerFieldsOk = validServerUrl(draft.serverUrl)
    && validAuthMethod(draft.authMethod)
    && validGcpProject(draft.gcpProject)
    && validGcpLocation(draft.gcpLocation);
  const check = useProgramCheck(draft.program);
  const ids = new Set([...engines.map((engine) => engine.id), ...store.instances.map((entry) => entry.id)]);
  const newId = create ? newInstanceId(local ? "acp" : instance.driver, draft.name, ids) : instance.id;
  const aliasesReady = create !== undefined || bindingLoaded;
  const ready = changed && compactOk && baseUrlOk && envOk && providerFieldsOk && !check.blocks && !store.disabled && !saving && validInstanceId(newId)
    && aliasesReady && (!requiredProgram(instance.driver) || draft.program.trim() !== "") && (!create || draft.name.trim() !== "");
  const fields = (): Record<string, JsonValue | undefined> => {
    const parsedLaunchArgs = parseArgs(draft.launchArgs);
    return {
      name: draft.name.trim() || undefined,
      accent: accentColor(draft.accent) ?? undefined,
      program: draft.program.trim() || undefined,
      auto_compact_window: draft.compact.trim() || undefined,
      ...(claudeDriver ? { config_dir: draft.configDir.trim() || undefined, base_url: draft.baseUrl.trim() || undefined } : {}),
      ...(isNative ? {} : { args: parseArgs(draft.args) }),
      ...(isNative ? {} : { launch_args: parsedLaunchArgs.length > 0 ? parsedLaunchArgs : undefined }),
      environment: envRowsToRecord(draft.envRows),
      projects: draft.projects.length > 0 ? draft.projects : undefined,
      server_url: draft.serverUrl.trim() || undefined,
      auth_method: draft.authMethod.trim() || undefined,
      gcp_project: draft.gcpProject.trim() || undefined,
      gcp_location: draft.gcpLocation.trim() || undefined,
    };
  };
  const persist = async () => {
    setSaving(true);
    const next: ProviderInstanceRecord = { ...instance, id: newId, enabled: true };
    const failure = create
      ? await store.save([...store.raw, { id: newId, driver: instance.driver, enabled: true, ...Object.fromEntries(Object.entries(fields()).filter(([, value]) => value !== undefined)) } as JsonValue])
      : await store.save(patchInstance(store.raw, instance.id, fields()));
    setSaving(false);
    if (failure) { setReason(failure); return; }
    onSaved?.(next);
    close();
  };
  const parseHost = (url: string) => {
    try { return new URL(url).hostname; } catch { return url; }
  };
  const oldEndpoint = (claudeDriver ? first.baseUrl : first.serverUrl).trim();
  const newEndpoint = (claudeDriver ? draft.baseUrl : draft.serverUrl).trim();
  const endpointChanged = !create && oldEndpoint !== newEndpoint;
  const aliases = savedAliases ?? secretKeys;
  // Fields other than the endpoint; they are saved before the endpoint moves so a refused rebind never strands them.
  const otherChanged = !create && (first.name !== draft.name || first.accent !== draft.accent || first.program !== draft.program
    || first.compact !== draft.compact || first.configDir !== draft.configDir || first.args !== draft.args || first.launchArgs !== draft.launchArgs
    || first.authMethod !== draft.authMethod || first.gcpProject !== draft.gcpProject || first.gcpLocation !== draft.gcpLocation
    || !sameEnvRows(first.envRows, draft.envRows) || !sameStringList(first.projects, draft.projects));
  const fieldsWithoutEndpoint = (): Record<string, JsonValue | undefined> => ({
    ...fields(),
    ...(claudeDriver ? { base_url: first.baseUrl.trim() || undefined } : { server_url: first.serverUrl.trim() || undefined }),
  });
  /** A stored credential never moves to a changed endpoint silently: bind it explicitly or keep the saved endpoint. */
  const submit = async () => {
    // Without the binding read the alias list is unknown; refuse rather than move a credential unconfirmed.
    if (!aliasesReady) return;
    if (endpointChanged && aliases.length > 0) {
      setBinding({ oldEndpoint, newEndpoint, oldHost: parseHost(oldEndpoint), newHost: parseHost(newEndpoint), aliases });
      return;
    }
    await persist();
  };
  /** Confirmed binding: the service moves the endpoint and stores the binding; a refusal writes nothing. */
  const bindAndSave = async () => {
    if (!binding) return;
    setSaving(true);
    setReason(null);
    try {
      if (otherChanged) {
        const failure = await store.save(patchInstance(store.raw, instance.id, fieldsWithoutEndpoint()));
        if (failure) { setReason(failure); setSaving(false); return; }
      }
      const result = await api.setProviderInstanceEndpoint(instance.id, {
        endpoint: binding.newEndpoint,
        credential_aliases: binding.aliases,
        ...(!otherChanged && store.revision ? { expected_revision: store.revision } : {}),
      });
      store.reload();
      onSaved?.(result.instance as unknown as ProviderInstanceRecord);
      setBinding(null);
      setSaving(false);
      close();
    } catch (failure) {
      const apiFailure = failure instanceof ApiFailure ? failure : toFailure(failure);
      setBinding(null);
      setSaving(false);
      setReason(apiFailure.code === "endpoint_binding_required"
        ? "The saved credential was not rebound. The endpoint did not move; rebind every saved credential and try again."
        : apiFailure.code === "settings_conflict"
          ? "Settings changed while you edited. Close and reopen this account before saving the endpoint."
          : apiFailure.message);
    }
  };
  const pathLabel = local || driver?.tier === "acp" ? "Executable" : "Binary path";
  const colors = draft.accent && !(INSTANCE_COLORS as readonly string[]).includes(draft.accent) ? [...INSTANCE_COLORS, draft.accent] : INSTANCE_COLORS;
  return (
    <>
    <Dialog title={create?.title ?? `Edit ${driver?.name ?? instance.driver}${instance.name ? ` · ${instance.name}` : ""}`} onClose={close} busy={saving} className="provider-dialog"
      footer={<><NativeButton data-dialog-focus onClick={close} disabled={saving}>Cancel</NativeButton><NativeButton variant="primary" disabled={!ready} onClick={() => void submit()}>Save</NativeButton></>}>
      {bindingError ? (
        <Callout
          title="Couldn’t read the saved credential binding"
          tone="alert"
          role="alert"
          actions={<NativeButton size="sm" onClick={() => setBindingAttempt((value) => value + 1)}>Retry binding read</NativeButton>}
        >
          <p>
            {bindingError} Saving is paused so a saved credential never moves to a new endpoint without the explicit binding
            confirmation. Retry the binding read, or Cancel.
          </p>
        </Callout>
      ) : null}
      <div className="fld">
        <label htmlFor="instance-name">Display name</label>
        <input id="instance-name" value={draft.name} spellCheck={false} onChange={(event) => set({ name: event.target.value })} />
      </div>
      <div className="fld" role="group" aria-label="Colour">
        <label>Colour</label>
        <div className="swatches">
          {colors.map((color) => (
            <button key={color} type="button" className="swatch" style={{ background: color }} aria-label={`Colour ${color}`} aria-pressed={draft.accent === color}
              onClick={() => set({ accent: draft.accent === color ? "" : color })} />
          ))}
        </div>
      </div>
      <div className={reason || check.problem ? "fld error" : "fld"}>
        <label htmlFor="instance-program">{pathLabel}</label>
        <input id="instance-program" className="mono" value={draft.program} spellCheck={false} aria-invalid={reason || check.problem ? true : undefined}
          aria-describedby={reason || check.problem || check.found ? "instance-program-note" : undefined}
          onChange={(event) => set({ program: event.target.value })} onBlur={check.run} />
        {reason || check.problem ? <small id="instance-program-note" className="err" role="alert">{reason ?? check.problem}</small>
          : check.found ? <small id="instance-program-note" className="hint">{check.found}</small> : null}
      </div>
      {claudeDriver ? (
        <>
          <div className={compactOk ? "fld" : "fld error"}>
            <label htmlFor="instance-compact">Auto-compact window</label>
            <input id="instance-compact" inputMode="numeric" placeholder="Default" value={draft.compact} spellCheck={false} onChange={(event) => set({ compact: event.target.value })} />
            {compactOk ? <small className="hint">100,000 to 1,000,000 tokens. Empty uses Claude’s default.</small> : <small className="err">Use 100000 to 1000000.</small>}
          </div>
          <div className="fld">
            <label htmlFor="instance-config-dir">Config directory</label>
            <input id="instance-config-dir" className="mono" placeholder="~/.claude-work" value={draft.configDir} spellCheck={false} onChange={(event) => set({ configDir: event.target.value })} />
            <small className="hint">Sets CLAUDE_CONFIG_DIR for this account. Empty uses Claude’s default.</small>
          </div>
          <div className={baseUrlOk ? "fld" : "fld error"}>
            <label htmlFor="instance-base-url">Router base URL</label>
            <input id="instance-base-url" className="mono" placeholder="https://router.example.com" value={draft.baseUrl} spellCheck={false} aria-invalid={baseUrlOk ? undefined : true} onChange={(event) => set({ baseUrl: event.target.value })} />
            {baseUrlOk ? <small className="hint">Sets ANTHROPIC_BASE_URL for this instance. Empty uses Anthropic directly.</small> : <small className="err">Use an https:// URL or a loopback http:// URL.</small>}
          </div>
        </>
      ) : null}
      {isNative ? null : (
        <div className="fld">
          <label htmlFor="instance-args">Arguments</label>
          <input id="instance-args" className="mono" value={draft.args} spellCheck={false} onChange={(event) => set({ args: event.target.value })} />
          <small className="hint">Added after the command every time.</small>
        </div>
      )}
      <InstanceProviderFields
        driverId={instance.driver}
        isNative={isNative}
        draft={{
          serverUrl: draft.serverUrl,
          authMethod: draft.authMethod,
          gcpProject: draft.gcpProject,
          gcpLocation: draft.gcpLocation,
          launchArgs: draft.launchArgs,
        }}
        onChange={(patch) => set(patch)}
        disabled={saving}
      />
      <InstanceEnvSection
        rows={draft.envRows}
        onChange={(envRows) => set({ envRows })}
        disabled={saving}
      />
      <InstanceSecretsSection
        instanceId={instance.id}
        isCreate={Boolean(create)}
        disabled={saving}
      />
      <InstanceProjectsSection
        selected={draft.projects}
        onChange={(projects) => set({ projects })}
        disabled={saving}
      />
    </Dialog>
    {binding ? (
      <Dialog
        title={`Send ${binding.aliases.join(", ")} to a new endpoint?`}
        onClose={() => setBinding(null)}
        busy={saving}
        footer={<>
          <NativeButton data-dialog-focus disabled={saving} onClick={() => { setBinding(null); close(); }}>
            Cancel · keep {binding.oldHost}
          </NativeButton>
          <NativeButton variant="danger" busy={saving} onClick={() => void bindAndSave()}>
            Bind {binding.aliases.join(", ")} to {binding.newHost}
          </NativeButton>
        </>}
      >
        <p>
          The credential <b>{binding.aliases.join(", ")}</b> is bound to {binding.oldHost}. The new endpoint is {binding.newHost}. Orbyn
          will not send the credential to the new address until you bind it explicitly.
        </p>
        <div className="pw-facts">
          <div className="pw-fact"><small>Saved binding</small><b>{binding.oldEndpoint} · {binding.oldHost}</b></div>
          <div className="pw-fact"><small>Entered endpoint</small><b>{binding.newEndpoint} · {binding.newHost}</b></div>
          <div className="pw-fact"><small>Credential alias</small><b>{binding.aliases.join(", ")} · saved for this account</b></div>
          <div className="pw-fact"><small>Scope</small><b>This account only; other accounts keep their bindings</b></div>
          <div className="pw-fact"><small>Money spent</small><b>None: binding sends no paid model traffic</b></div>
        </div>
        <p>
          Cancel keeps the saved endpoint {binding.oldHost} and leaves {binding.aliases.join(", ")} untouched. Binding moves the binding
          explicitly through the service; the next request may then use it. A failed request never falls back to another credential or endpoint.
        </p>
      </Dialog>
    ) : null}
    </>
  );
}
