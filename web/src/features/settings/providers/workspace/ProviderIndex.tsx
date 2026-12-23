/** Settings → Providers index (frame providers-index): six priority harnesses, the truthful limited adapter and other providers. */
import { Plus, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import type { ReadinessStep } from "../../../../generated/ReadinessStep";
import type { ProviderEntry } from "../../../../generated/ProviderEntry";
import type { ProviderList } from "../../../../generated/ProviderList";
import { useEngineModels } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton, ToggleSwitch } from "../../../../ui/native";
import { useProvidersInUse } from "../ProviderTable";
import {
  PRIORITY_PROVIDERS, STEP_LABELS, authRequired, authText, baseEngineFor, defaultModelSummary, familyOf, formatProbeTime,
  isCustomAdapter, priorityFamilyOf, readinessStatus, setupFailure, stageOf, useReadiness,
  type ProviderOpenOptions,
} from "./providerWorkspaceData";
import { Mark, TonePill } from "./providerReadinessUi";
import type { InstanceStore } from "../ProviderInstances";
import { LocalCommandRow } from "../instances/LocalCommandRow";
import type { ProviderInstanceRecord } from "../providerInstanceData";

type Openable = { onOpen(id: string, options?: ProviderOpenOptions): void };

function runtimeCell(engine: EngineStatus | null, record: ReturnType<typeof useReadiness>["record"]): string {
  if (!engine || !engine.installed) return "—";
  return engine.version ?? record?.runtime.version ?? "—";
}

function accountLines(engine: EngineStatus | null, record: ReturnType<typeof useReadiness>["record"], allEngines: readonly EngineStatus[], instances: readonly ProviderInstanceRecord[], limited: boolean): string[] {
  if (!engine) return ["—"];
  if (limited) return ["Declared only"];
  const family = familyOf(engine);
  const instanceEngines = allEngines.filter((entry) => entry.instance_of === family);
  if (instanceEngines.length > 0) {
    const lines: string[] = [];
    const includeBase = family === "deepseek" || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
    if (includeBase) lines.push(authText(engine, record));
    for (const instance of instanceEngines) {
      const stored = instances.find((entry) => entry.id === instance.id);
      const name = stored?.name ?? instance.id;
      if (family === "opencode") lines.push(`${name} · ${stored?.server_url ? "compatible endpoint" : "native login"}`);
      else lines.push(instance.account ? `${name} · ${instance.account}` : authText(instance, null));
    }
    return lines;
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") {
    return [authRequired(engine)];
  }
  if (engine.auth === "unknown") return [record?.account ? `Signed in · ${record.account}` : "Sign-in unknown"];
  if (engine.auth === "not_applicable") return ["Sign-in not required"];
  return [authText(engine, record)];
}

function defaultModelCell({ engine, models, limited, status, canModels }: {
  engine: EngineStatus | null;
  models: EngineModels | null;
  limited: boolean;
  status: { label: string; failing?: string };
  canModels: boolean;
}): { main: string; small: string } {
  if (!engine) return { main: "—", small: "Not set up" };
  if (limited) {
    const fallback = models?.models.find((model) => model.is_default) ?? models?.models[0] ?? null;
    return fallback
      ? { main: fallback.label, small: "Default only · unverified" }
      : { main: "—", small: "Default only · unverified" };
  }
  const failingCell = () => ({
    main: "—",
    small: status.failing === "Authenticated" ? authRequired(engine) : "Not ready",
  });
  if (status.failing && !canModels) return failingCell();
  if (models && models.models.length > 0) return defaultModelSummary(engine, models);
  if (models && models.models.length === 0) {
    return status.failing ? failingCell() : { main: "—", small: "No models" };
  }
  if (status.failing) return failingCell();
  return { main: "—", small: canModels ? "Models not read yet" : "Not read" };
}

function IndexRow({ title, kind, openId, engine, entry, allEngines, instances, inUse, limited, onOpen, openable, fallbackNote, offline, epoch }: {
  title: string;
  kind: string;
  openId: string;
  engine: EngineStatus | null;
  entry?: ProviderEntry;
  allEngines: readonly EngineStatus[];
  instances: readonly ProviderInstanceRecord[];
  inUse: ReturnType<typeof useProvidersInUse>;
  limited: boolean;
  openable: boolean;
  fallbackNote?: string;
  offline: boolean;
  epoch: number;
} & Openable) {
  const { record, checking, error } = useReadiness(engine, epoch);
  // While setup (install/executable/sign-in) is failing, the setup card owns the recovery actions and Use waits for Recheck;
  // the provider row stays clickable so users can always inspect detail, runtime, connections, and custom instances.
  const setup = setupFailure(record, engine, limited);
  const canModels = engine !== null && engine.installed && engine.auth !== "logged_out" && engine.start_issue?.kind !== "signed_out";
  const models = useEngineModels(canModels ? engine.id : null);
  const status = engine
    ? readinessStatus(record, { limited, loading: checking && !record, error: error !== null, offline, engine })
    : entry?.labels.includes("cant_start")
      ? { label: "Can't start", tone: "wait" as const }
      : { label: "Not found", tone: "muted" as const };
  const model = defaultModelCell({ engine, models, limited, status, canModels });
  const account = accountLines(engine, record, allEngines, instances, limited);
  const rowButton = openable ? (
    <button type="button" className="pw-row-open" data-pw-open={openId} aria-label={`Open ${title}`} onClick={() => onOpen(openId)}>
      <Mark engine={engine ?? { id: title, name: title }} />
      <span className="pw-row-name">
        <b>{title}</b>
        <small>{engine ? kind : fallbackNote ?? entry?.note ?? "Not set up"}</small>
      </span>
    </button>
  ) : (
    <span className="pw-row-static">
      <Mark engine={{ id: entry?.id ?? title, name: title }} />
      <span className="pw-row-name"><b>{title}</b><small>{fallbackNote ?? entry?.note ?? "External"}</small></span>
    </span>
  );
  return (
    <tr role="row">
      <th scope="row" role="rowheader" className="pw-row-provider">{rowButton}</th>
      <td role="cell" data-label="Runtime">{runtimeCell(engine, record)}</td>
      <td role="cell" data-label="Readiness">
        <TonePill tone={status.tone} label={status.label} />
        {limited && record ? <small className="pw-cell-note">Limited support</small> : null}
      </td>
      <td role="cell" data-label="Account">{account.map((line, index) => <span key={index} className="pw-account-line" title={line}>{line}</span>)}</td>
      <td role="cell" data-label="Default model"><b>{model.main}</b><small>{model.small}</small></td>
      <td role="cell" data-label="In use">
        {engine ? (
          <ToggleSwitch
            checked={!inUse.off.includes(engine.id)}
            onChange={(checked) => void inUse.set(engine.id, checked)}
            label={`Use ${engine.name}`}
            disabled={inUse.blocked || setup !== null}
            className="setting-toggle-bare"
          />
        ) : "—"}
      </td>
    </tr>
  );
}

/** One recoverable setup card: its provider's first failing step is install/executable/sign-in. Another window may finish
 * setup; Recheck refreshes the shared readiness record and enables the existing Use/Open actions without a reload. */
function SetupWatcher({ engine, epoch, onOpen, onRecheckProvider }: {
  engine: EngineStatus;
  epoch: number;
  onOpen(id: string, options?: ProviderOpenOptions): void;
  onRecheckProvider(id: string): Promise<void>;
}) {
  const { record, checking, error } = useReadiness(engine, epoch);
  const [seen, setSeen] = useState<ReadinessStep | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const [recheckFailure, setRecheckFailure] = useState<string | null>(null);
  const setup = setupFailure(record, engine, isCustomAdapter(engine));
  // A failed Recheck keeps the last record visible but is never silent: the card names the failure and offers Recheck again.
  const failure = recheckFailure ?? error;
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const synced = useRef<string | null>(null);
  useEffect(() => { if (setup && setup.step !== seen) setSeen(setup.step); }, [setup, seen]);
  // A Recheck can see an installation or sign-in another window finished; read the engine list again so the rows match the record.
  useEffect(() => {
    if (setup || !seen || !record) return;
    const key = `${record.first_failing_step ?? "ready"}:${record.runtime.path ?? ""}:${record.runtime.version ?? ""}:${record.account ?? ""}`;
    if (synced.current === key) return;
    synced.current = key;
    void refreshEngines();
  }, [setup, seen, record, refreshEngines]);
  const recheck = async () => {
    setRechecking(true);
    setRecheckFailure(null);
    try {
      await onRecheckProvider(engine.id);
    } catch (cause) {
      setRecheckFailure(cause instanceof Error && cause.message ? cause.message : "Couldn't recheck this provider.");
    } finally {
      setRechecking(false);
    }
  };
  // A manual Recheck is never disabled by another probe in flight: clicking it starts a fresh probe that supersedes the old one.
  const checkingNote = checking && !rechecking ? <span className="pw-muted" role="status">Checking…</span> : null;
  const failureNote = failure ? (
    <span className="pw-setup-error" role="alert">Couldn’t recheck {engine.name}: {failure}</span>
  ) : null;
  if (setup && record) {
    const stage = stageOf(record, setup.step);
    const reason = setup.step === "authenticated"
      ? authRequired(engine)
      : stage?.detail?.replace(/\.+$/, "") || "Setup required";
    return (
      <section className="pw-setup-card" aria-label={`${engine.name} setup`} data-pw-setup={engine.id}>
        <div className="pw-setup-summary">
          <strong>{engine.name}</strong>
          <span className="pw-setup-sep" aria-hidden="true">·</span>
          <span className="pw-setup-reason">{reason}</span>
        </div>
        <div className="pw-setup-actions">
          {checkingNote}
          {setup.action === "connections" ? (
            <NativeButton size="sm" variant="primary" onClick={() => onOpen(engine.id, { tab: "Connections" })}>Open connections</NativeButton>
          ) : null}
          {setup.action === "sign_in" ? (
            <NativeButton size="sm" variant="primary" onClick={() => onOpen(engine.id, { tab: "Connections", signIn: true })}>Sign in</NativeButton>
          ) : null}
          {setup.action === "locate_executable" ? (
            <NativeButton size="sm" variant="primary" onClick={() => onOpen(engine.id, { tab: "Runtime", dialog: "locate" })}>Locate executable</NativeButton>
          ) : null}
          <NativeButton size="sm" busy={rechecking} onClick={() => void recheck()}>Recheck</NativeButton>
        </div>
        {failureNote}
      </section>
    );
  }
  if (!seen || !record) return null;
  const status = readinessStatus(record, { limited: false, engine });
  return (
    <section className="pw-setup-card" data-pw-setup={engine.id} data-pw-setup-done="true" aria-label={`${engine.name} setup`}>
      <div className="pw-setup-summary">
        <strong>{engine.name}</strong>
        <TonePill tone={status.tone} label={status.label} />
        <span className="pw-setup-reason">{STEP_LABELS[seen]} completed at {formatProbeTime(record.probed_at)}</span>
      </div>
      <div className="pw-setup-actions">
        {checkingNote}
        <NativeButton size="sm" busy={rechecking} onClick={() => void recheck()}>Recheck</NativeButton>
      </div>
      {failureNote}
    </section>
  );
}

/** One strip per base provider whose first failing step is install/executable/sign-in. Instances share their base provider. */
function SetupCards({ engines, epoch, onOpen, onRecheckProvider }: {
  engines: readonly EngineStatus[];
  epoch: number;
  onOpen(id: string, options?: ProviderOpenOptions): void;
  onRecheckProvider(id: string): Promise<void>;
}) {
  return (
    <div className="pw-setup-cards">
      {engines.filter((engine) => !engine.instance_of).map((engine) => (
        <SetupWatcher key={engine.id} engine={engine} epoch={epoch} onOpen={onOpen} onRecheckProvider={onRecheckProvider} />
      ))}
    </div>
  );
}

export function ProviderIndex({ engines, catalog, store, onEditInstance, offline, checking, epoch, onOpen, onAddProvider, onRecheckAll, onRecheckProvider, note, footer }: {
  engines: readonly EngineStatus[];
  catalog: ProviderList | null;
  store: InstanceStore;
  onEditInstance(id: string): void;
  offline: boolean;
  checking: boolean;
  epoch: number;
  onOpen(id: string, options?: ProviderOpenOptions): void;
  onAddProvider(): void;
  onRecheckAll(): Promise<void>;
  /** Recheck one provider: read engines again, then refresh the shared readiness records. */
  onRecheckProvider(id: string): Promise<void>;
  note?: ReactNode;
  footer?: ReactNode;
} & Openable) {
  const [rechecking, setRechecking] = useState(false);
  const inUse = useProvidersInUse();
  const busy = checking || rechecking;
  const { instances } = store;
  // _local_acp has no parent Connections page. Keep the saved command manageable even without a runtime.
  const commands = instances.filter((instance) => instance.driver === "_local_acp"
    && !engines.some((engine) => engine.id === instance.id && engine.instance_of !== "_local_acp"));
  const catalogEntries = catalog?.providers ?? [];
  const baseEngines = engines.filter((engine) => !engine.instance_of);
  const priorityRows = PRIORITY_PROVIDERS.map((provider) => ({
    provider,
    engine: baseEngineFor(engines, provider.id),
    entry: catalogEntries.find((entry) => entry.id === provider.id),
  }));
  const customEngines = baseEngines.filter((engine) => isCustomAdapter(engine));
  const otherEngines = baseEngines.filter((engine) => !priorityFamilyOf(engine) && !isCustomAdapter(engine));
  const claimedCatalog = new Set([
    ...PRIORITY_PROVIDERS.map((provider) => provider.id),
    ...baseEngines.map((engine) => engine.id),
    ...commands.map((command) => command.id),
  ]);
  const otherCatalog = catalogEntries.filter((entry) => !claimedCatalog.has(entry.id) && !entry.registered && !entry.labels.includes("planned"));
  const priorityCustom = [
    ...priorityRows.map(({ provider, engine, entry }) => (
      <IndexRow
        key={provider.id}
        title={engine?.name ?? provider.name}
        kind={provider.kind}
        openId={engine?.id ?? provider.id}
        engine={engine}
        offline={offline}
        epoch={epoch}
        entry={entry}
        allEngines={engines}
        instances={instances}
        inUse={inUse}
        limited={false}
        openable
        onOpen={onOpen}
      />
    )),
    ...customEngines.map((engine) => (
      <IndexRow
        key={engine.id}
        title={engine.name}
        kind="Custom ACP · limited"
        openId={engine.id}
        engine={engine}
        offline={offline}
        epoch={epoch}
        entry={catalogEntries.find((entry) => entry.id === engine.id)}
        allEngines={engines}
        instances={instances}
        inUse={inUse}
        limited
        openable
        onOpen={onOpen}
      />
    )),
    ...commands.map((instance) => (
      <LocalCommandRow
        key={instance.id}
        instance={instance}
        offline={offline}
        epoch={epoch}
        engine={engines.find((engine) => engine.id === instance.id)}
        store={store}
        inUse={inUse}
        onEdit={() => onEditInstance(instance.id)}
      />
    )),
  ];
  const otherRows = [
    ...otherEngines.map((engine) => (
      <IndexRow
        key={engine.id}
        title={engine.name}
        kind={engine.tier === "acp" ? "External ACP" : "External CLI"}
        openId={engine.id}
        engine={engine}
        offline={offline}
        epoch={epoch}
        entry={catalogEntries.find((entry) => entry.id === engine.id)}
        allEngines={engines}
        instances={instances}
        inUse={inUse}
        limited={false}
        openable
        onOpen={onOpen}
      />
    )),
    ...otherCatalog.map((entry) => (
      <IndexRow
        key={entry.id}
        title={entry.name}
        kind={entry.note ?? "External"}
        openId={entry.id}
        engine={null}
        offline={offline}
        epoch={epoch}
        entry={entry}
        allEngines={engines}
        instances={instances}
        inUse={inUse}
        limited={false}
        openable={false}
        onOpen={onOpen}
      />
    )),
  ];

  const recheck = async () => {
    setRechecking(true);
    try {
      await onRecheckAll();
    } finally {
      setRechecking(false);
    }
  };

  return (
    <div className="pw-index">
      {inUse.error ? <p className="pw-error" role="alert">{inUse.error}</p> : null}
      <div className="pw-index-head">
        <p className="pw-subtitle">Connect and manage your AI coding providers.</p>
        <div className="pw-head-actions" data-pw-index-actions="">
          <NativeButton size="sm" busy={busy} icon={!busy ? <RefreshCw size={13} strokeWidth={1.5} aria-hidden /> : undefined} onClick={() => void recheck()}>
            Recheck
          </NativeButton>
          <NativeButton size="sm" variant="primary" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={onAddProvider}>
            Add provider
          </NativeButton>
        </div>
      </div>
      {note}
      {offline ? <p className="pw-muted">Showing the last known readiness and model lists while offline.</p> : null}
      <SetupCards engines={engines} epoch={epoch} onOpen={onOpen} onRecheckProvider={onRecheckProvider} />
      <div className="pw-table-wrap">
        <table className="pw-table" role="table" aria-label="Providers">
          <thead role="rowgroup">
            <tr role="row">
              <th scope="col" role="columnheader">Provider</th>
              <th scope="col" role="columnheader">Runtime</th>
              <th scope="col" role="columnheader">Readiness</th>
              <th scope="col" role="columnheader">Account</th>
              <th scope="col" role="columnheader">Default model</th>
              <th scope="col" role="columnheader">In use</th>
            </tr>
          </thead>
          <tbody role="rowgroup">{priorityCustom}</tbody>
        </table>
      </div>
      {otherRows.length > 0 ? (
        <>
          <h3 className="pw-h">Other providers on this computer</h3>
          <div className="pw-table-wrap">
            <table className="pw-table" role="table" aria-label="Other providers">
              <thead role="rowgroup">
                <tr role="row">
                  <th scope="col" role="columnheader">Provider</th>
                  <th scope="col" role="columnheader">Runtime</th>
                  <th scope="col" role="columnheader">Readiness</th>
                  <th scope="col" role="columnheader">Account</th>
                  <th scope="col" role="columnheader">Default model</th>
                  <th scope="col" role="columnheader">In use</th>
                </tr>
              </thead>
              <tbody role="rowgroup">{otherRows}</tbody>
            </table>
          </div>
        </>
      ) : null}
      {footer}
    </div>
  );
}
