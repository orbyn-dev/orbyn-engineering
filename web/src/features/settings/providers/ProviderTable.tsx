import { ChevronRight } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ApiFailure } from "../../../api/client";
import { listProviders, queryPreferences, updatePreferences } from "../api";
import type { ProviderEntry } from "../../../generated/ProviderEntry";
import type { ProviderList } from "../../../generated/ProviderList";
import { GROUPS, LABEL_TEXT, type PlaceKey, type VisibleProviderLabel } from "./providerLabels";
import type { EngineStatus } from "../../../api/types";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { isPreviewProvider, ProviderLogo } from "../../../product/ui/ProviderLogo";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeButton, StatusPill, ToggleSwitch, type StatusPillTone } from "../../../ui/native";
import type { InstanceStore } from "./ProviderInstances";
import { PreferenceInheritance } from "../rows/PreferenceInheritance";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { hasProviderDetail } from "./providerDetailFamily";

const KEY = "disabled_engines";

export type ProviderUseState = { state: "on" | "off" | "mixed" | "unknown"; enabledCount: number; totalCount: number };

export function providerUseState(row: ScopedPreferenceRow | undefined, id: string): ProviderUseState {
  if (!row) return { state: "unknown", enabledCount: 0, totalCount: 0 };
  const bad = (v: unknown) => !Array.isArray(v) || v.some((e) => typeof e !== "string");
  if (row.members.length > 0) {
    const total = row.members.length;
    if (row.members.some((m) => bad(m.view.value))) return { state: "unknown", enabledCount: 0, totalCount: total };
    const offCount = row.members.filter((m) => (m.view.value as string[]).includes(id)).length;
    return { state: offCount === total ? "off" : offCount === 0 ? "on" : "mixed", enabledCount: total - offCount, totalCount: total };
  }
  if (row.mixed || bad(row.value)) return { state: "unknown", enabledCount: 0, totalCount: 0 };
  const off = (row.value as string[]).includes(id);
  return { state: off ? "off" : "on", enabledCount: off ? 0 : 1, totalCount: 1 };
}

/** Which providers new threads may use here: the list holds the ones turned off. */
export function useProvidersInUse() {
  const scope = useSettingsScope();
  const query = scope?.active ? scope.query : {};
  const scopeKey = JSON.stringify(query);
  const scopeKeyRef = useRef(scopeKey);
  scopeKeyRef.current = scopeKey;
  const list = useAsync(`in-use:${scopeKey}`, (signal) => queryPreferences({ scope: query, keys: [KEY] }, signal), { keep: true });
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const lastEdit = useRef<PreferenceEdit | null>(null);
  const lastConflict = useRef(false);
  useEffect(() => { setError(null); lastEdit.current = null; lastConflict.current = false; }, [scopeKey]);
  const loadError = list.error?.message ?? null;
  const row = list.error ? undefined : list.data?.rows.find((entry) => entry.key === KEY);
  const off = Array.isArray(row?.value) ? row.value.filter((id): id is string => typeof id === "string") : [];
  const blocked = !row || Boolean(list.error) || list.refreshing || scope?.loading === true || scope?.catalog?.selection.kind === "unavailable";
  const reload = () => { setError(null); lastEdit.current = null; lastConflict.current = false; return list.reload(); };
  const write = async (edit: PreferenceEdit) => {
    if (!row || !list.data || pending.current || blocked) return;
    const sentScope = scopeKey;
    pending.current = true; lastEdit.current = edit; lastConflict.current = false; setError(null);
    try {
      await updatePreferences({ scope: query, membership_version: list.data.catalog.version, if_match: { [KEY]: row.revision }, edits: { [KEY]: edit } });
      if (scopeKeyRef.current !== sentScope) return;
      lastEdit.current = null; useUi.getState().bumpPreferencesRevision(); list.reload();
    } catch (failure) {
      if (scopeKeyRef.current !== sentScope) return;
      const parsed = toFailure(failure);
      lastConflict.current = parsed.code === "settings_conflict" || parsed.status === 409;
      setError(parsed.message);
    } finally { pending.current = false; }
  };
  const set = (id: string, on: boolean) => row?.mixed
    ? write({ op: "set_disabled_engine", engine: id, disabled: !on })
    : write({ op: "set", value: on ? off.filter((entry) => entry !== id) : [...new Set([...off, id])] });
  const retry = () => lastEdit.current && !lastConflict.current && !blocked ? write(lastEdit.current) : reload();
  return { row, off, blocked, error, loadError, stateOf: (id: string) => providerUseState(row, id), set, retry, reset: (ids: string[]) => write({ op: "reset_overrides", project_ids: ids }), reload, scope };
}

export function ProviderUseControl({ id, name, inUse, disabled = false }: {
  id: string; name: string; inUse: ReturnType<typeof useProvidersInUse>; disabled?: boolean;
}) {
  const descId = useId(), wrapRef = useRef<HTMLSpanElement | null>(null), restoreRef = useRef(false);
  const { state, enabledCount, totalCount } = inUse.stateOf(id);
  const label = `Use ${name}`, isDisabled = disabled || inUse.blocked;
  useLayoutEffect(() => {
    if (inUse.error) { restoreRef.current = false; return; }
    if (state !== "mixed" && restoreRef.current) {
      restoreRef.current = false;
      const active = document.activeElement;
      if (!active || active === document.body || active === document.documentElement) wrapRef.current?.querySelector<HTMLButtonElement>("button")?.focus();
    }
  }, [state, inUse.error]);
  if (state === "mixed") {
    return (
      <span ref={wrapRef} className="pw-use-mixed" data-disabled={isDisabled ? "true" : undefined}>
        <button type="button" role="checkbox" aria-checked="mixed" aria-label={label} aria-describedby={descId} disabled={isDisabled} className="native-toggle-track" data-checked="mixed"
          onClick={(e) => { if (document.activeElement === e.currentTarget) restoreRef.current = true; void inUse.set(id, true); }}>
          <span className="native-toggle-thumb" aria-hidden="true" />
        </button>
        <span id={descId} className="pw-use-mixed-label">Mixed<span className="sr-only"> ({enabledCount} of {totalCount} projects)</span></span>
      </span>
    );
  }
  return <span ref={wrapRef}><ToggleSwitch checked={state === "on"} onChange={(checked) => void inUse.set(id, checked)} label={label} disabled={isDisabled || state === "unknown"} hideLabel /></span>;
}

export function ProviderUseAlert({ inUse }: { inUse: ReturnType<typeof useProvidersInUse> }) {
  const message = inUse.loadError ?? inUse.error;
  return message ? <p className="pw-error pw-use-alert" role="alert"><span>{message}</span> <NativeButton size="sm" onClick={() => void (inUse.loadError ? inUse.reload() : inUse.retry())}>Retry</NativeButton></p> : null;
}

/** The status cell: what the person has to do, else that the provider is ready. A listed engine that was not found says so through its label. */
function Status({ engine, labelled, entry }: { engine: EngineStatus; labelled: boolean; entry?: ProviderEntry }) {
  if (!engine.installed) return labelled ? null : <StatusPill tone="failed" label="Not found" />;
  // A failed start the service reported beats "Ready"; the label chip for it is not drawn a second time (see `Labels`).
  const startFailed = engine.start_issue?.kind === "failed" || entry?.labels.includes("start_failed");
  if (startFailed) return <StatusPill tone="failed" label="Start failed" />;
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out" || entry?.labels.includes("signed_out")) {
    return <StatusPill tone="waiting" label="Signed out" />;
  }
  // Found but unable to start beats Ready and Update; its chip is not drawn a second time (see `Labels`).
  if (entry?.labels.includes("cant_start")) return <StatusPill tone="failed" label={LABEL_TEXT.cant_start} />;
  if (engine.latest && engine.version && engine.latest !== engine.version) return <StatusPill tone="waiting" label={`Update ${engine.latest}`} />;
  return <StatusPill tone="done" label="Ready" />;
}

/** An instance is named `Provider · Name`: the provider leads the row, and the instance's own name opens the line under it. */
function rowNames(engine: EngineStatus): { title: string; label: string | null } {
  const at = engine.instance_of ? engine.name.indexOf(" · ") : -1;
  return at < 0 ? { title: engine.name, label: null } : { title: engine.name.slice(0, at), label: engine.name.slice(at + 3) };
}

/** The line under a provider's name: which instance, who is signed in, and what the service says about its state. */
const subtitle = (engine: EngineStatus, note?: string | null) => {
  const via = engine.tier === "acp" && !note ? "via ACP" : null;
  const who = engine.auth === "logged_out" ? "Not signed in" : engine.auth === "logged_in" ? engine.account ?? "Signed in" : null;
  return [rowNames(engine).label, via ?? (engine.tier === "acp" ? null : who), note].filter(Boolean).join(" · ") || null;
};

function labelTone(label: VisibleProviderLabel): StatusPillTone {
  if (label === "not_found" || label === "cant_start" || label === "start_failed") return "failed";
  if (label === "signed_out") return "waiting";
  return "idle";
}

/** The labels the service gives a provider: what Orbyn has not seen or cannot control. */
function Labels({ entry, showsCantStart = false }: { entry: ProviderEntry | undefined; showsCantStart?: boolean }) {
  // Signed out, Start failed and Can’t start are the Status cell's words where it draws them, so they are not repeated as chips.
  // Unbuilt "planned" chips are omitted in shipping UI.
  return <>{entry?.labels
    .filter((label): label is VisibleProviderLabel => label !== "planned" && label !== "signed_out" && label !== "start_failed" && !(showsCantStart && label === "cant_start"))
    .map((label) => <StatusPill key={label} tone={labelTone(label)} label={LABEL_TEXT[label]} />)}</>;
}

/** The grouped list, read again whenever the engines change. `null` until the service answers or when it cannot. */
export function useProviderList(engines: EngineStatus[]) {
  const key = engines.map((engine) => [engine.id, engine.installed, engine.auth, engine.version ?? "", engine.instance_of ?? "", engine.compatibility?.status ?? "",
    engine.capabilities.managed, engine.capabilities.approvals].join(":")).join();
  const list = useAsync(`provider-list:${key}`, (signal) => listProviders(signal), { keep: true });
  return { catalog: list.data, reload: list.reload };
}

/** One row per provider and provider instance. A row opens its detail; Edit and In use belong to instances. */
export function ProviderTable({ engines, store, onOpen, onEdit, catalog = null }: {
  engines: EngineStatus[];
  store: InstanceStore;
  onOpen(id: string): void;
  onEdit(id: string): void;
  /** The grouped list. Without it, one flat table of the engines. */
  catalog?: ProviderList | null;
}) {
  const inUse = useProvidersInUse();
  const threads = useWorkspace((state) => state.threads);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const pushToast = useUi((state) => state.pushToast);
  const [removing, setRemoving] = useState<EngineStatus | null>(null);
  const row = inUse.row;
  const all = inUse.scope?.catalog?.selection.kind === "all_projects";
  const head = (
    <div role="row" className="set-tr h">
      <span /><span role="columnheader">Provider</span><span role="columnheader">Version</span><span role="columnheader">Status</span><span />
      <span role="columnheader" className="set-inuse-head">In use{row?.project_scoped ? (
        <PreferenceInheritance row={{ key: KEY, title: "Providers in use" }} view={row.members[0]?.view ?? row.environment} global={row.environment}
          members={row.members} mixed={row.mixed} overrides={all ? row.overrides : []} disabled={inUse.blocked}
          onResetOverrides={(ids) => void inUse.reset(ids)}
          onOpenOverride={(id) => {
            const group = inUse.scope?.catalog?.groups.find((entry) => entry.members.some((member) => member.project_id === id));
            if (group) inUse.scope?.select({ kind: "checkout", group_key: group.key, project_id: id });
          }} portal />
      ) : null}</span>
    </div>
  );
  const engineRow = (engine: EngineStatus, entry?: ProviderEntry) => {
    const note = subtitle(engine, entry?.note);
    const title = rowNames(engine).title;
    // The row's own name opens it; an instance keeps its whole `Provider · Name` (the visible name is split).
    const accessibleName = engine.name;
    const instance = store.instances.find((candidate) => candidate.id === engine.id);
    const openable = hasProviderDetail(engine) && (entry?.openable ?? true);
    const removableLocalAcp = instance?.driver === "_local_acp" && !openable;
    const running = removableLocalAcp ? Object.values(threads).find((t) => t.engine === engine.id && t.active_run !== null) : undefined;
    const runningReason = running ? `A thread is running on ${engine.name}: “${running.title}”. Stop it, then remove it.` : null;
    const isDeepSeek = (engine.instance_of ?? engine.id) === "deepseek";
    const signedOutCommand = !isDeepSeek && engine.installed
      && (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out" || entry?.labels.includes("signed_out"))
      ? engine.sign_in_command
      : null;
    const preview = isPreviewProvider(engine);
    const installHint = !engine.installed && isDeepSeek
      ? (engine.install_command ?? "npm install -g --ignore-scripts @deepseek-ai/dsh")
      : null;
    const statusNode = <Status engine={engine} labelled={entry?.labels.includes("not_found") ?? false} entry={entry} />;
    const labelsNode = <Labels entry={entry} showsCantStart={engine.installed} />;
    const inUseSwitch = row ? <ProviderUseControl id={engine.id} name={accessibleName} inUse={inUse} /> : null;
    return (
      <div key={engine.id} role="row" className={openable ? "set-tr set-tr-open" : "set-tr"} onClick={openable ? () => onOpen(engine.id) : undefined}>
        <span role="cell">
          <span
            className="set-mark set-mark-logo"
            title={engine.name}
            style={engine.accent ? { background: engine.accent, color: "#fff", borderColor: "transparent" } : undefined}
          >
            <ProviderLogo engine={engine} size={16} decorative />
          </span>
        </span>
        <span role="cell">
          <span className="prov-name-row">
            {openable
              ? <button type="button" className="set-row-open name" aria-label={accessibleName} onClick={(event) => { event.stopPropagation(); onOpen(engine.id); }}>{title}<ChevronRight size={12} aria-hidden /></button>
              : <span className="name">{title}</span>}
            {preview ? <StatusPill tone="preview" label="Preview" /> : null}
          </span>
          {note ? <span className="sub">{note}</span> : null}
          {isDeepSeek ? <span className="sub mono" title="DeepSeek Harness (dsh) over ACP">dsh · ACP</span> : null}
          {installHint ? <span className="sub mono">{installHint}</span> : null}
          {signedOutCommand ? <span className="sub mono">{signedOutCommand}</span> : null}
          {runningReason ? <span className="sub">{runningReason}</span> : null}
        </span>
        <span role="cell" className="t3">{engine.version ?? ""}</span>
        <span role="cell" className="set-states">{statusNode}{labelsNode}</span>
        <span role="cell" className={removableLocalAcp ? "row-actions" : undefined}>
          {instance ? <NativeButton size="sm" aria-label={`Edit ${engine.name}`} onClick={(event) => { event.stopPropagation(); onEdit(engine.id); }}>Edit</NativeButton> : null}
          {removableLocalAcp ? (
            <NativeButton
              size="sm"
              variant="ghost"
              className="set-remove"
              aria-label={`Remove ${engine.name}`}
              disabled={store.disabled || running !== undefined}
              title={runningReason ?? undefined}
              onClick={(event) => { event.stopPropagation(); setRemoving(engine); }}
            >
              Remove…
            </NativeButton>
          ) : null}
        </span>
        <span role="cell" onClick={(event) => event.stopPropagation()}>{inUseSwitch}</span>
      </div>
    );
  };
  // A row with no engine behind it has nothing to open, sign in to or switch: only its words.
  const plainRow = (entry: ProviderEntry) => (
    <div key={entry.id} role="row" className="set-tr">
      <span role="cell"><span className="set-mark set-mark-logo" title={entry.name}><ProviderLogo provider={entry.id} size={16} decorative /></span></span>
      <span role="cell">
        <span className="prov-name-row">
          <span className="name">{entry.name}</span>
          {isPreviewProvider({ id: entry.id, name: entry.name }) ? <StatusPill tone="preview" label="Preview" /> : null}
        </span>
        {entry.id === "deepseek" ? <span className="sub mono" title="DeepSeek Harness (dsh) over ACP">dsh · ACP</span> : null}
        {entry.note ? <span className="sub">{entry.note}</span> : null}
      </span>
      <span role="cell" /><span role="cell" className="set-states"><Labels entry={entry} /></span><span role="cell" /><span role="cell" />
    </div>
  );
  // Every registered engine has a row, whether or not the list has heard of it yet: a newly added or
  // misconfigured instance must stay editable. Only built detail pages may open.
  // The list adds its labels and the rows that are not engines.
  const places = (() => {
    if (!catalog || catalog.providers.length === 0) return null;
    const rows: { place: PlaceKey; node: ReactNode }[] = [];
    for (const engine of engines) {
      const entry = catalog.providers.find((candidate) => candidate.id === engine.id && candidate.registered)
        ?? { id: engine.id, name: engine.name, group: engine.installed ? "in_use" : "not_found", labels: engine.installed ? [] : ["not_found"], registered: true, openable: true } satisfies ProviderEntry;
      if (entry.group === "planned") continue;
      const startable = entry.group === "in_use" || entry.group === "found" || entry.group === "more";
      const place: PlaceKey = startable ? (inUse.stateOf(engine.id).state === "off" ? (entry.group === "more" ? "more" : "found") : "in_use") : entry.group;
      rows.push({ place, node: engineRow(engine, entry) });
    }
    for (const entry of catalog.providers) {
      if (entry.registered || entry.group === "planned" || entry.labels.includes("planned")) continue;
      rows.push({ place: entry.group === "in_use" ? "found" : entry.group, node: plainRow(entry) });
    }
    return rows;
  })();
  const runningForRemoving = removing
    ? Object.values(threads).find((t) => t.engine === removing.id && t.active_run !== null)
    : undefined;
  return (
    <>
      <div className="set-tbl prov" role="table" aria-label="Providers">
        {head}
        {places ? GROUPS.map(({ place, heading, note }) => ({ heading, note, nodes: places.filter((one) => one.place === place).map((one) => one.node) })).filter((part) => part.nodes.length > 0).map(({ heading, note, nodes }) => (
          <div key={heading} role="rowgroup" aria-label={heading}>
            <div role="row" className="set-grp-row"><span role="rowheader" className="set-grp">{heading}</span></div>
            {note ? <div role="row" className="set-grp-row"><span role="cell" className="setting-line-desc">{note}</span></div> : null}
            {nodes}
          </div>
        )) : engines.map((engine) => engineRow(engine))}
      </div>
      {(inUse.loadError || inUse.error) ? <p className="field-error" role="alert">{inUse.loadError ?? inUse.error} <NativeButton size="sm" onClick={() => void (inUse.loadError ? inUse.reload() : inUse.retry())}>Retry</NativeButton></p> : null}
      {removing ? (
        <ConfirmDialog
          title={`Remove ${removing.name}?`}
          confirmLabel="Remove"
          tone="danger"
          confirmDisabled={store.disabled || runningForRemoving !== undefined}
          onClose={() => setRemoving(null)}
          onConfirm={async () => {
            if (runningForRemoving) {
              throw new ApiFailure("engine_busy", `A thread is running on ${removing.name}: “${runningForRemoving.title}”. Stop it, then remove it.`, 0);
            }
            if (store.disabled) {
              throw new ApiFailure("save_failed", "Provider instances cannot be changed right now.", 0);
            }
            const reason = await store.save(
              store.raw.filter((value) => (value as { id?: string } | null)?.id !== removing.id),
            );
            if (reason) throw new ApiFailure("save_failed", reason, 0);
            await refreshEngines();
            pushToast(`${removing.name} removed`);
          }}
        >
          <p>It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
