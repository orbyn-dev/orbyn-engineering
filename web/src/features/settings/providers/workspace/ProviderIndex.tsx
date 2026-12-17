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
  PRIORITY_PROVIDERS, SETUP_ACTION_LABEL, STEP_LABELS, authText, baseEngineFor, defaultModelSummary, familyOf, formatProbeTime,
  instancesOf, isCustomAdapter, priorityFamilyOf, readinessStatus, setupFailure, shortenHome, stageOf, useReadiness,
  type ProviderOpenOptions,
} from "./providerWorkspaceData";
import { Callout, Mark, TonePill } from "./providerReadinessUi";
import type { ProviderInstanceRecord } from "../providerInstanceData";

type Openable = { onOpen(id: string, options?: ProviderOpenOptions): void };

function runtimeCell(engine: EngineStatus | null, record: ReturnType<typeof useReadiness>["record"]): string {
  if (!engine) return "—";
  const version = engine.version ?? record?.runtime.version ?? "—";
  if (!engine.installed) return `${version} · not found`;
  if (record?.runtime.source === "bundled") return `${version} · bundled`;
  const first = record?.first_failing_step;
  let state = "found";
  if (first === "runtime_installed" || first === "runtime_reachable") state = "installed";
  else if (familyOf(engine) === "opencode") state = first ? "installed" : "reachable";
  else if (first) state = familyOf(engine) === "antigravity" ? "installed" : "found";
  return `${version} · ${state}`;
}

function accountLines(engine: EngineStatus | null, record: ReturnType<typeof useReadiness>["record"], allEngines: readonly EngineStatus[], instances: readonly ProviderInstanceRecord[], limited: boolean): string[] {
  if (!engine) return ["—"];
  if (limited) return ["Declared only"];
  const family = familyOf(engine);
  const instanceEngines = allEngines.filter((entry) => entry.instance_of === family);
  if (instanceEngines.length > 0) {
    const lines: string[] = [];
    const includeBase = engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account);
    if (includeBase) lines.push(authText(engine, record));
    for (const instance of instanceEngines) {
      const stored = instances.find((entry) => entry.id === instance.id);
      const name = stored?.name ?? instance.id;
      if (family === "opencode") lines.push(`${name} · ${stored?.server_url ? "compatible endpoint" : "native login"}`);
      else lines.push(instance.account ? `${name} · ${instance.account}` : authText(instance, null));
    }
    return lines;
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") return ["Sign in required"];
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
  if (status.failing && !canModels) return { main: "—", small: `First failing step: ${status.failing}` };
  if (models && models.models.length > 0) return defaultModelSummary(engine, models);
  if (models && models.models.length === 0) {
    return { main: "—", small: status.failing ? `First failing step: ${status.failing}` : "No models" };
  }
  if (status.failing) return { main: "—", small: `First failing step: ${status.failing}` };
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
  // While setup (install/executable/sign-in) is failing, the setup card owns the recovery actions; Use/Open wait for Recheck.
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
    <button type="button" className="pw-row-open" data-pw-open={openId} aria-label={`Open ${title}`} disabled={setup !== null} onClick={() => onOpen(openId)}>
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
    <tr>
      <th scope="row" className="pw-row-provider">{rowButton}</th>
      <td>{runtimeCell(engine, record)}</td>
      <td>
        <TonePill tone={status.tone} label={status.label} />
        {limited && record ? <small className="pw-cell-note">Truthful limited UI · no undeclared controls</small> : null}
      </td>
      <td>{account.map((line, index) => <span key={index} className="pw-account-line">{line}</span>)}</td>
      <td><b>{model.main}</b><small>{model.small}</small></td>
      <td>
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
    <Callout title={`Couldn’t recheck ${engine.name}`} tone="alert" role="alert">
      <p>{failure} Showing the last known record; nothing was installed or changed. Try Recheck again.</p>
    </Callout>
  ) : null;
  if (setup && record) {
    const stage = stageOf(record, setup.step);
    const detail = (stage?.detail ?? (stage?.status === "unknown" ? "not verified" : "not ready")).replace(/\.+$/, "");
    const fix = setup.action
      ? `Use ${SETUP_ACTION_LABEL[setup.action]} to fix it here, or Recheck once another window has finished`
      : "Recheck once another window has finished";
    return (
      <section className="pw-setup-card" aria-label={`Recoverable setup card · ${engine.name}`} data-pw-setup={engine.id}>
        <div className="pw-account-head">
          <h3>Recoverable setup card · {engine.name}</h3>
          <TonePill tone="wait" label="Needs recheck" />
          <span className="pw-grow" />
          <TonePill tone="muted" label={STEP_LABELS[setup.step]} />
        </div>
        <p>
          Another window may finish setting up {engine.name}. {STEP_LABELS[setup.step]} is failing: {detail}. {fix}; your unsent
          draft is kept and no second installation is started.
        </p>
        {failureNote}
        <div className="pw-controls">
          {checkingNote}
          {setup.action === "sign_in" ? (
            <NativeButton size="sm" variant="primary" onClick={() => onOpen(engine.id, { tab: "Connections", signIn: true })}>Sign in</NativeButton>
          ) : null}
          {setup.action === "locate_executable" ? (
            <NativeButton size="sm" variant="primary" onClick={() => onOpen(engine.id, { tab: "Runtime", dialog: "locate" })}>Locate executable</NativeButton>
          ) : null}
          {setup.action === "repair" ? (
            <NativeButton size="sm" variant="primary" onClick={() => onOpen(engine.id, { tab: "Runtime", dialog: "repair" })}>Repair Orbyn</NativeButton>
          ) : null}
          <NativeButton size="sm" busy={rechecking} onClick={() => void recheck()}>Recheck</NativeButton>
        </div>
      </section>
    );
  }
  if (!seen || !record) return null;
  const status = readinessStatus(record, { limited: false, engine });
  return (
    <section className="pw-setup-card" data-pw-setup={engine.id} data-pw-setup-done="true" aria-label={`Recoverable setup card · ${engine.name}`}>
      <div className="pw-account-head">
        <h3>Recoverable setup card · {engine.name}</h3>
        <TonePill tone={status.tone} label={status.label} />
      </div>
      <p>
        Another window finished setting up {engine.name}. {STEP_LABELS[seen]} completed at {formatProbeTime(record.probed_at)}. The
        existing provider actions are enabled; open or use {engine.name} from the list. Your unsent draft is kept and no second
        installation is started.
      </p>
      {failureNote}
      <div className="pw-controls">
        {checkingNote}
        <NativeButton size="sm" busy={rechecking} onClick={() => void recheck()}>Recheck</NativeButton>
      </div>
    </section>
  );
}

/** One card per base provider whose first failing step is install/executable/sign-in. Instances share their base provider. */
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

/** The frame's "Installed is not usable" callout: names the first provider that is installed but failing, when there is one. */
function InstalledNotUsable({ engines, onOpen, onOpenStates, epoch }: {
  engines: readonly EngineStatus[];
  onOpen(id: string): void;
  onOpenStates(): void;
  epoch: number;
}) {
  const candidates = engines.filter((engine) => engine.installed && !engine.instance_of
    && (engine.auth === "logged_out" || engine.start_issue || engine.problem));
  const candidate = candidates.find((engine) => priorityFamilyOf(engine) || isCustomAdapter(engine)) ?? null;
  const { record } = useReadiness(candidate, epoch);
  const instances = candidate ? instancesOf(engines, familyOf(candidate)) : [];
  // The setup card owns recovery while install/executable/sign-in fails; the callout must not offer an enabled Open the rows wait on.
  const setup = setupFailure(record, candidate, candidate ? isCustomAdapter(candidate) : false);
  if (!candidate || !record) {
    return (
      <Callout
        title="Installed is not usable"
        tone="warn"
        actions={<NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>}
      >
        <p>
          An installed app or executable is not a usable provider. Orbyn cannot authenticate, list models or start a session
          until the failing step passes. Installed, reachable, authenticated, model available and able to start a session are
          separate steps; each row shows its first failing step.
        </p>
      </Callout>
    );
  }
  const status = readinessStatus(record, { limited: isCustomAdapter(candidate), engine: candidate });
  const action = record.actions.includes("sign_in") ? "Sign in" : record.actions.includes("repair") ? "Repair Orbyn" : "Recheck";
  const account = authText(candidate, record);
  return (
    <Callout
      title="Installed is not usable"
      tone="warn"
      actions={<>
        <NativeButton size="sm" variant="primary" disabled={setup !== null} onClick={() => onOpen(candidate.id)}>Open {candidate.name}</NativeButton>
        <NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>
      </>}
    >
      <p>
        {candidate.name}’s app and executable exist{record.runtime.path ? ` at ${shortenHome(record.runtime.path)}` : ""} on this Mac,
        but Orbyn cannot authenticate, list models or start a session. Its row shows the first failing step ({status.failing ?? "not verified"})
        and the {action} action. Account: {account}.{instances.length > 0 ? ` ${instances.length} named account${instances.length === 1 ? "" : "s"} kept.` : ""}
      </p>
    </Callout>
  );
}

export function ProviderIndex({ engines, catalog, instances, offline, checking, epoch, onOpen, onAddProvider, onRecheckAll, onRecheckProvider, onOpenStates, onOpenShared, note, footer }: {
  engines: readonly EngineStatus[];
  catalog: ProviderList | null;
  instances: readonly ProviderInstanceRecord[];
  offline: boolean;
  checking: boolean;
  epoch: number;
  onOpen(id: string, options?: ProviderOpenOptions): void;
  onAddProvider(): void;
  onRecheckAll(): Promise<void>;
  /** Recheck one provider: read engines again, then refresh the shared readiness records. */
  onRecheckProvider(id: string): Promise<void>;
  onOpenStates(): void;
  onOpenShared(): void;
  note?: ReactNode;
  footer?: ReactNode;
} & Openable) {
  const [rechecking, setRechecking] = useState(false);
  const inUse = useProvidersInUse();
  const busy = checking || rechecking;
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
      <p className="pw-subtitle">
        Choose a provider to configure its runtime, connections, models, behavior and usage. One readiness record per executable,
        profile, account and host is shared by Settings, Crew setup and the chat picker.
      </p>
      {note}
      {offline ? <p className="pw-muted">Showing the last known readiness and model lists while offline.</p> : null}
      <SetupCards engines={engines} epoch={epoch} onOpen={onOpen} onRecheckProvider={onRecheckProvider} />
      <div className="pw-table-wrap">
        <table className="pw-table" aria-label="Providers">
          <thead>
            <tr>
              <th scope="col">Provider</th>
              <th scope="col">Runtime</th>
              <th scope="col">Readiness</th>
              <th scope="col">Account</th>
              <th scope="col">Default model</th>
              <th scope="col">In use</th>
            </tr>
          </thead>
          <tbody>{priorityCustom}</tbody>
        </table>
      </div>
      {otherRows.length > 0 ? (
        <>
          <h3 className="pw-h">Other providers on this computer</h3>
          <div className="pw-table-wrap">
            <table className="pw-table" aria-label="Other providers">
              <thead>
                <tr>
                  <th scope="col">Provider</th>
                  <th scope="col">Runtime</th>
                  <th scope="col">Readiness</th>
                  <th scope="col">Account</th>
                  <th scope="col">Default model</th>
                </tr>
              </thead>
              <tbody>{otherRows}</tbody>
            </table>
          </div>
        </>
      ) : null}
      <Callout
        title="Readiness is shared"
        actions={<NativeButton size="sm" onClick={onOpenShared}>See the shared record</NativeButton>}
      >
        <p>
          Settings, Crew setup and the chat picker show the same steps, first failing step and last probe. Locate executable
          appears only for external providers; DeepSeek Harness is bundled and offers Repair Orbyn instead.
        </p>
      </Callout>
      <InstalledNotUsable engines={engines} onOpen={onOpen} onOpenStates={onOpenStates} epoch={epoch} />
      <div className="pw-controls">
        <NativeButton size="sm" variant="primary" busy={busy} icon={!busy ? <RefreshCw size={13} strokeWidth={1.5} aria-hidden /> : undefined} onClick={() => void recheck()}>
          Recheck all
        </NativeButton>
        <NativeButton size="sm" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={onAddProvider}>
          Add custom adapter
        </NativeButton>
      </div>
      {footer}
    </div>
  );
}
