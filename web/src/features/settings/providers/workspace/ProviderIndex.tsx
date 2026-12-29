/** Settings → Providers index: top Model defaults card, single-column master list with inline quick-fix actions. */
import { Plus, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import type { ProviderEntry } from "../../../../generated/ProviderEntry";
import type { ProviderList } from "../../../../generated/ProviderList";
import type { ReadinessStep } from "../../../../generated/ReadinessStep";
import { useEngineModels } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton, ToggleSwitch } from "../../../../ui/native";
import { UtilityModelRow } from "../../pages/TextGenerators";
import { FallbackModel, ProjectModelDefaults } from "../../projects/ProjectModelDefaults";
import { useSettingsScope } from "../../rows/SettingsScopeContext";
import { useProvidersInUse } from "../ProviderTable";
import {
  ORBYN_HARNESS_ENGINE_ID, PRIORITY_PROVIDERS, authText, baseEngineFor, defaultModelSummary, familyOf,
  isBuiltinHarness, isCustomAdapter, priorityFamilyOf, readinessStatus, setupFailure, useReadiness,
  type ProviderOpenOptions,
} from "./providerWorkspaceData";
import { Mark, TonePill } from "./providerReadinessUi";
import type { InstanceStore } from "../ProviderInstances";
import { LocalCommandRow } from "../instances/LocalCommandRow";
import type { ProviderInstanceRecord } from "../providerInstanceData";

function runtimeCell(engine: EngineStatus | null, record: ReturnType<typeof useReadiness>["record"]): string {
  if (!engine || !engine.installed) return "—";
  return engine.version ?? record?.runtime.version ?? "—";
}

const isSignedOut = (engine: EngineStatus) =>
  engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out";

function accountLines(engine: EngineStatus | null, record: ReturnType<typeof useReadiness>["record"], allEngines: readonly EngineStatus[], instances: readonly ProviderInstanceRecord[], limited: boolean): string[] {
  if (!engine) return ["—"];
  if (limited) return ["Declared only"];
  const family = familyOf(engine);
  const instanceEngines = allEngines.filter((entry) => entry.instance_of === family);
  if (instanceEngines.length > 0) {
    const lines: string[] = [];
    const includeBase = family === "deepseek" || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
    if (includeBase) lines.push(isSignedOut(engine) ? "—" : authText(engine, record));
    for (const instance of instanceEngines) {
      const stored = instances.find((entry) => entry.id === instance.id);
      const name = stored?.name ?? instance.id;
      if (family === "opencode") lines.push(`${name} · ${stored?.server_url ? "compatible endpoint" : "native login"}`);
      else lines.push(instance.account ? `${name} · ${instance.account}` : isSignedOut(instance) ? `${name} · —` : authText(instance, null));
    }
    return lines;
  }
  if (isSignedOut(engine)) {
    return ["—"];
  }
  if (engine.auth === "unknown") return [record?.account ? `Signed in · ${record.account}` : isCustomAdapter(engine) ? "No sign-in action" : "Sign-in unknown"];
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
    small: status.failing === "Authenticated" ? "" : "Not ready",
  });
  if (status.failing && !canModels) return failingCell();
  if (models && models.models.length > 0) return defaultModelSummary(models);
  if (models && models.models.length === 0) {
    return status.failing ? failingCell() : { main: "—", small: "No models" };
  }
  if (status.failing) return failingCell();
  return { main: "—", small: canModels ? "Models not read yet" : "Not read" };
}

function IndexRow({ title, kind, openId, engine, entry, allEngines, instances, inUse, limited, onOpen, openable, offline, epoch }: {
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
  offline: boolean;
  epoch: number;
  onOpen(id: string, options?: ProviderOpenOptions): void;
}) {
  const { record, checking, error } = useReadiness(engine, epoch);
  const setup = setupFailure(record, engine, limited);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const [seenFailure, setSeenFailure] = useState<ReadinessStep | null>(null);
  const synced = useRef<string | null>(null);
  useEffect(() => {
    if (setup && setup.step !== seenFailure) setSeenFailure(setup.step);
  }, [setup, seenFailure]);
  // If Recheck observes setup completed in another window, re-read engines so the row matches.
  useEffect(() => {
    if (setup || !seenFailure || !record) return;
    const key = `${record.first_failing_step ?? "ready"}:${record.runtime.path ?? ""}:${record.runtime.version ?? ""}:${record.account ?? ""}`;
    if (synced.current === key) return;
    synced.current = key;
    void refreshEngines();
  }, [setup, seenFailure, record, refreshEngines]);

  const canModels = engine !== null && engine.installed && engine.auth !== "logged_out" && engine.start_issue?.kind !== "signed_out";
  const models = useEngineModels(canModels ? engine.id : null);
  const status = engine
    ? readinessStatus(record, { limited, loading: checking && !record, error: error !== null, offline, engine })
    : entry?.labels.includes("cant_start")
      ? { label: "Can't start", tone: "wait" as const }
      : { label: "Not found", tone: "muted" as const };
  const model = defaultModelCell({ engine, models, limited, status, canModels });
  const account = accountLines(engine, record, allEngines, instances, limited);
  const quickFix = setup && record ? (
    setup.action === "sign_in" ? (
      <NativeButton size="sm" variant="primary" data-provider-action={openId} aria-label={`Sign in to ${title}`} onClick={() => onOpen(openId, { tab: "Account & Connection", signIn: true })}>
        Sign in
      </NativeButton>
    ) : setup.action === "connections" ? (
      <NativeButton size="sm" variant="primary" data-provider-action={openId} aria-label={`Add key for ${title}`} onClick={() => onOpen(openId, { tab: "Account & Connection", signIn: true })}>
        Add key
      </NativeButton>
    ) : setup.action === "locate_executable" ? (
      <NativeButton size="sm" variant="primary" data-provider-action={openId} aria-label={`Locate ${title}`} onClick={() => onOpen(openId, { tab: "Advanced", dialog: "locate" })}>
        Locate
      </NativeButton>
    ) : null
  ) : null;
  const rowButton = openable ? (
    <button type="button" className="pw-row-open" data-pw-open={openId} aria-label={`Open ${title}`} onClick={() => onOpen(openId)}>
      <Mark engine={engine ?? { id: title, name: title }} />
      <span className="pw-row-name">
        <b>{title}</b>
        <small>{engine ? kind : entry?.note ?? "Not set up"}</small>
      </span>
    </button>
  ) : (
    <span className="pw-row-static">
      <Mark engine={{ id: entry?.id ?? title, name: title }} />
      <span className="pw-row-name"><b>{title}</b><small>{entry?.note ?? "External"}</small></span>
    </span>
  );
  return (
    <tr role="row" data-provider-row={openId}>
      <th scope="row" role="rowheader" className="pw-row-provider">{rowButton}</th>
      <td role="cell" data-label="Runtime">{runtimeCell(engine, record)}</td>
      <td role="cell" data-label="Readiness">
        <div className="pw-readiness-cell">
          <TonePill tone={status.tone} label={status.label} />
          {quickFix}
        </div>
        {limited && record ? <small className="pw-cell-note">Limited support</small> : null}
      </td>
      <td role="cell" data-label="Account">{account.map((line, index) => <span key={index} className="pw-account-line" title={line}>{line}</span>)}</td>
      <td role="cell" data-label="Default model"><b>{model.main}</b>{model.small ? <small>{model.small}</small> : null}</td>
      <td role="cell" data-label="In use">
        {engine ? (
          <ToggleSwitch
            checked={!inUse.off.includes(engine.id)}
            onChange={(checked) => void inUse.set(engine.id, checked)}
            label={`Use ${engine.name}`}
            disabled={inUse.blocked || setup !== null}
            hideLabel
          />
        ) : "—"}
      </td>
    </tr>
  );
}

export function ProviderIndex({ engines, catalog, store, onEditInstance, offline, checking, epoch, onOpen, onAddProvider, onRecheckAll, note, footer }: {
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
  note?: ReactNode;
  footer?: ReactNode;
}) {
  const scope = useSettingsScope();
  const query = scope?.active ? scope.query : {};
  const defaultsBlocked = Boolean(scope?.loading || scope?.error);
  const [rechecking, setRechecking] = useState(false);
  const recheckBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreRecheckRef = useRef(false);
  const wasBusyRef = useRef(false);
  const inUse = useProvidersInUse();
  const busy = checking || rechecking;

  useEffect(() => {
    const done = wasBusyRef.current && !busy;
    wasBusyRef.current = busy;
    if (!done || !restoreRecheckRef.current) return;
    restoreRecheckRef.current = false;
    const btn = recheckBtnRef.current, active = document.activeElement;
    if ((!active || active === document.body || active === document.documentElement || active === btn) && btn?.isConnected && !btn.disabled) btn.focus();
  }, [busy]);
  const { instances } = store;
  // _local_acp has no parent Connections page. Keep the saved command manageable even without a runtime.
  const commands = instances.filter((instance) => instance.driver === "_local_acp"
    && !engines.some((engine) => engine.id === instance.id && engine.instance_of !== "_local_acp"));
  const catalogEntries = catalog?.providers ?? [];
  const baseEngines = engines.filter((engine) => !engine.instance_of && !isBuiltinHarness(engine));
  const priorityRows = PRIORITY_PROVIDERS.map((provider) => ({
    provider,
    engine: baseEngineFor(engines, provider.id),
    entry: catalogEntries.find((entry) => entry.id === provider.id),
  }));
  const customEngines = baseEngines.filter((engine) => isCustomAdapter(engine));
  const otherEngines = baseEngines.filter((engine) => !priorityFamilyOf(engine) && !isCustomAdapter(engine));
  const claimedCatalog = new Set([
    ORBYN_HARNESS_ENGINE_ID,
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
    if (recheckBtnRef.current && document.activeElement === recheckBtnRef.current) {
      restoreRecheckRef.current = true;
    }
    setRechecking(true);
    try {
      await onRecheckAll();
    } finally {
      setRechecking(false);
    }
  };

  return (
    <div className="pw-index" data-layout-mode="single-column">
      <section className="pw-defaults-card" aria-label="Model defaults" data-section="model-defaults">
        <div className="pw-defaults-head">
          <h2 className="pw-card-title">Model defaults</h2>
          <span className="pw-defaults-hint">Applies to new threads</span>
        </div>
        <ProjectModelDefaults query={query} disabled={defaultsBlocked} />
        <FallbackModel disabled={defaultsBlocked} />
        <UtilityModelRow />
      </section>
      {inUse.error ? <p className="pw-error" role="alert">{inUse.error}</p> : null}
      <div id="providers-index-head" tabIndex={-1} className="pw-index-head">
        <div>
          <h2 className="pw-card-title">Providers</h2>
          <p className="pw-subtitle">Connect accounts, API keys, or local executables inline.</p>
        </div>
        <div className="pw-head-actions" data-pw-index-actions="">
          <NativeButton ref={recheckBtnRef} size="sm" busy={busy} icon={!busy ? <RefreshCw size={13} strokeWidth={1.5} aria-hidden /> : undefined} onClick={() => void recheck()}>
            Recheck
          </NativeButton>
          <NativeButton size="sm" variant="primary" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={onAddProvider}>
            Add provider
          </NativeButton>
        </div>
      </div>
      {note}
      {offline ? <p className="pw-muted">Showing the last known readiness and model lists while offline.</p> : null}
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
