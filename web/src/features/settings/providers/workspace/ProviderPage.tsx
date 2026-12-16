/** One selected harness: header, tabs, area content and the repair/locate/remove dialogs (frames provider-*). */
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode, type RefObject } from "react";
import { useAppUpdateOrbyn } from "../../../enginehost";
import { EngineHostBanner } from "../../engineHost/HostCard";
import { ConfirmDialog, Dialog } from "../../../../ui/Dialog";
import { NativeButton } from "../../../../ui/native";
import type { EngineStatus } from "../../../../api/types";
import { useEngineCapabilities } from "../../../../product/engines/readiness";
import { useEngineModels, useModelStore } from "../../../../product/state/modelStore";
import { navigate } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { BehaviorArea } from "./areas/providerBehaviorArea";
import { ConfigArea } from "./areas/providerConfigArea";
import { ConnectionsArea } from "./areas/providerConnectionsArea";
import { ModelsArea } from "./areas/providerModelsArea";
import { RuntimeArea } from "./providerRuntimeArea";
import { RuntimeExtras } from "./providerRuntimeExtras";
import { UsageArea } from "./areas/providerUsageArea";
import { TonePill } from "./providerReadinessUi";
import {
  LIMITED_TABS, PROVIDER_TABS, STEP_LABELS, displayedActions, familyOf, isCustomAdapter, providerInitials,
  readinessStatus, readinessStagePlan, shortenHome, useProviderUsage, useReadiness,
  type ProviderTab, type ReadinessRecord,
} from "./providerWorkspaceData";
import type { ProviderInstanceRecord } from "../providerInstanceData";
import type { InstanceStore } from "../ProviderInstances";

const AREA_TITLE: Record<ProviderTab, string> = {
  Runtime: "", Connections: "Connections", Models: "Models", Behavior: "Behavior", Config: "Config ownership", Usage: "Usage",
};

export interface ProviderPageProps {
  engines: readonly EngineStatus[];
  engine: EngineStatus;
  instances: readonly ProviderInstanceRecord[];
  store: InstanceStore;
  offline: boolean;
  tab: ProviderTab;
  /** Incremented by the workspace when another page (such as the shared record) asks to land on the sign-in controls. */
  signInToken: number;
  onTab(tab: ProviderTab): void;
  headingRef: RefObject<HTMLHeadingElement | null>;
  onAddProvider(): void;
  onEditInstance(id: string): void;
  onAddAccount(driver: string): void;
  onOpenStates(): void;
  onOpenShared(id?: string): void;
  onGone(): void;
}

function diagnostics(engine: EngineStatus, record: ReadinessRecord | null): string {
  const lines = [
    "Orbyn provider diagnostics",
    `Provider: ${engine.name} (${engine.id})${engine.instance_of ? ` · instance of ${engine.instance_of}` : ""}`,
    `Tier: ${engine.tier} · support: ${engine.support}`,
  ];
  if (!record) {
    lines.push("Readiness: not read");
    return lines.join("\n");
  }
  lines.push(`Readiness key: ${record.key}`);
  lines.push(`Evidence: ${record.evidence} · probed at ${record.probed_at} · generation ${record.generation}`);
  lines.push(`Runtime: source=${record.runtime.source} version=${record.runtime.version ?? "-"} path=${record.runtime.path ?? "-"} host=${record.host}`);
  lines.push(`Profile: ${record.profile ?? "-"}`);
  lines.push(`Stages: ${readinessStagePlan(record).map((stage) => `${STEP_LABELS[stage.step]}=${stage.status}`).join("; ")}`);
  lines.push(`First failing step: ${record.first_failing_step ? STEP_LABELS[record.first_failing_step] : "none"}`);
  lines.push(`Actions: ${record.actions.join(", ") || "none"}`);
  lines.push(`Role capabilities: follow_up=${record.role_capabilities.follow_up} steer=${record.role_capabilities.steer} stop=${record.role_capabilities.stop} resume=${record.role_capabilities.resume} skills=${record.role_capabilities.skills}`);
  lines.push("No secrets, tokens, environment values or account aliases are included.");
  return lines.join("\n");
}

function RepairDialog({ onClose, onDone, onRecheck }: { onClose(): void; onDone(): void; onRecheck(): void | Promise<void> }) {
  const update = useAppUpdateOrbyn();
  const body = (
    <>
      <p>
        The bundled runtime needs repair. Repairing Orbyn restores the signed Orbyn runtime and validates its manifest before
        activation. Your drafts, sessions and the Orbyn-owned ACP profile are kept.
      </p>
      <ul className="pw-key-list">
        <li>Restores the signed Orbyn runtime and validates its manifest before activation.</li>
        <li>Keeps the Orbyn-owned ACP profile, saved sessions and unsent drafts.</li>
        <li>Never runs an external installer, searches PATH, or falls back to a global DeepSeek CLI.</li>
        <li>Leaves external installations and user data untouched.</li>
      </ul>
      <p className="pw-muted">
        Repair uses Orbyn’s app update or reinstall surface. Other providers stay available while it is repaired.
      </p>
    </>
  );
  if (update) {
    return (
      <ConfirmDialog
        title="Repair Orbyn?"
        confirmLabel="Repair Orbyn"
        onClose={onClose}
        onConfirm={async () => { await update(); await onRecheck(); onDone(); }}
      >
        {body}
      </ConfirmDialog>
    );
  }
  return (
    <Dialog
      title="Repair Orbyn"
      onClose={onClose}
      footer={<>
        <NativeButton data-dialog-focus onClick={onClose}>Close</NativeButton>
        <NativeButton variant="primary" onClick={() => { onClose(); navigate({ name: "settings", section: "maintenance" }); }}>Open app updates</NativeButton>
      </>}
    >
      {body}
      <p>
        No Orbyn update is ready to install on this computer yet. Open app updates to download or reinstall Orbyn, then Recheck.
        This screen never runs an external installer or PATH runtime.
      </p>
    </Dialog>
  );
}

function LocateDialog({ engine, record, onClose, onConnections, onAddProvider, onRecheck }: {
  engine: EngineStatus;
  record: ReadinessRecord | null;
  onClose(): void;
  onConnections(): void;
  onAddProvider(): void;
  onRecheck(): void;
}) {
  const family = familyOf(engine);
  return (
    <Dialog
      title="Locate executable"
      onClose={onClose}
      footer={<>
        <NativeButton data-dialog-focus onClick={onClose}>Close</NativeButton>
        <NativeButton onClick={onConnections}>Open Connections</NativeButton>
        <NativeButton onClick={onAddProvider}>Add provider</NativeButton>
        <NativeButton variant="primary" onClick={onRecheck}>Recheck</NativeButton>
      </>}
    >
      <p>
        Orbyn can’t save a chosen executable for {engine.name} from this screen yet. This service has no per-provider executable path
        setting, so discovery keeps using the executable it finds and never silently switches paths.
      </p>
      <div className="pw-box">
        <b>What Orbyn reads today</b>
        <p>
          Executable: {record?.runtime.path ? shortenHome(record.runtime.path) : engine.path ? shortenHome(engine.path) : "not reported"} ·
          Runtime source: {record?.runtime.source ?? "not read yet"}. A path override that breaks should be explained with alternatives;
          Orbyn never silently changes it.
        </p>
      </div>
      <p>What you can do today:</p>
      <ul className="pw-key-list">
        {family === "claude" ? <li>Claude Code has a Claude path setting (Claude (SDK) or Claude (CLI)) under Connections.</li> : null}
        {family === "antigravity" ? <li>Antigravity uses its app or Orbyn’s managed runtime; open Connections to install or configure it.</li> : null}
        <li>Add a named account with a chosen executable under Connections → Add an account, or add a custom adapter from the provider index.</li>
        <li>Recheck after changing anything outside Orbyn; no restart is needed for a recheck.</li>
      </ul>
      <p className="pw-muted">
        Needed endpoint: a per-provider executable override (for example PUT /api/engines/:id/executable with a validated path and a
        readiness record that reports the chosen source and explains a broken override).
      </p>
    </Dialog>
  );
}

export function ProviderPage(props: ProviderPageProps) {
  const {
    engines, engine, instances, store, offline, tab, signInToken, onTab, headingRef, onAddProvider, onEditInstance, onAddAccount,
    onOpenStates, onOpenShared, onGone,
  } = props;
  const { record, checking, error: readinessError, refresh } = useReadiness(engine);
  const { entry } = useEngineCapabilities(engine.id);
  const models = useEngineModels(engine.id);
  const limited = isCustomAdapter(engine);
  const family = familyOf(engine);
  const status = readinessStatus(record, { limited, loading: checking && !record, error: readinessError !== null, offline, engine });
  const repair = record !== null && record.runtime.source === "bundled"
    && (record.first_failing_step === "runtime_installed" || record.first_failing_step === "runtime_reachable");
  const displayName = engine.name;
  const title = `${displayName}${repair ? " · Repair" : tab === "Runtime" ? "" : ` · ${AREA_TITLE[tab]}`}`;
  const tabs = limited ? LIMITED_TABS : PROVIDER_TABS;
  const usage = useProviderUsage(engine, tab === "Usage");
  const [dialog, setDialog] = useState<"repair" | "locate" | "remove" | null>(null);
  const [localSignIn, setLocalSignIn] = useState(0);
  const signInFocus = signInToken + localSignIn;
  useEffect(() => { if (tab !== "Connections") setLocalSignIn(0); }, [tab]);
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const pushToast = useUi((state) => state.pushToast);
  const modelLoading = useModelStore((state) => state.loading[engine.id] ?? false);
  const acts = displayedActions(record, engine, limited);
  const canModels = engine.installed && engine.auth !== "logged_out" && engine.start_issue?.kind !== "signed_out";

  const recheck = async () => {
    await refreshEngines();
    refresh();
    void useModelStore.getState().revalidate(engine.id).catch(() => undefined);
  };
  const refreshModels = async (accountId = engine.id) => {
    await useModelStore.getState().reload(accountId);
    if (accountId === engine.id) { await refreshEngines(); refresh(); }
  };
  const signIn = () => {
    if (tab === "Connections") setLocalSignIn((value) => value + 1);
    else { onTab("Connections"); setLocalSignIn(1); }
  };
  const copyDiagnostics = async () => {
    try {
      await navigator.clipboard.writeText(diagnostics(engine, record));
      pushToast("Diagnostics copied");
    } catch {
      pushToast("Couldn’t copy diagnostics");
    }
  };
  const moveTab = (next: ProviderTab) => {
    onTab(next);
    tabRefs.current[next]?.focus();
  };
  const selectTab = (next: ProviderTab) => {
    onTab(next);
  };
  const onTabKeys = (event: ReactKeyboardEvent<HTMLButtonElement>, index: number) => {
    const keys = ["ArrowRight", "ArrowLeft", "Home", "End"];
    if (!keys.includes(event.key)) return;
    event.preventDefault();
    const at = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length;
    const next = tabs[at];
    if (next) moveTab(next);
  };

  const runtimeKind = record?.runtime.source === "bundled" ? "Bundled runtime" : family === "opencode" ? "External server" : "External CLI";
  const version = engine.version ?? record?.runtime.version;
  const path = record?.runtime.path ?? engine.path;
  let subtitle: string;
  if (limited) {
    subtitle = ["Custom ACP", `${engine.name === "Custom adapter" ? engine.id : engine.name}${version ? ` ${version}` : ""}`, "external", engine.support === "unknown" ? "untested" : engine.support].join(" · ");
  } else if (family === "deepseek") {
    subtitle = "Bundled runtime · Orbyn-owned ACP profile · Local service on this Mac";
  } else if (family === "antigravity" && path) {
    subtitle = `External CLI · ${shortenHome(path)}${version ? ` · v${version}` : ""}`;
  } else {
    subtitle = [runtimeKind, version ?? "version unknown", record && record.host !== "local" ? record.host : "Local service on this Mac"].join(" · ");
  }

  const headerActions: ReactNode[] = [];
  if (acts.includes("locate_executable")) {
    headerActions.push(<NativeButton key="locate" size="sm" onClick={() => setDialog("locate")}>Locate executable</NativeButton>);
  }
  if (repair) {
    headerActions.push(<NativeButton key="copy" size="sm" onClick={() => void copyDiagnostics()}>Copy diagnostics</NativeButton>);
  }
  if (!limited && !repair && canModels && (tab === "Runtime" || tab === "Models")) {
    headerActions.push(<NativeButton key="refresh" size="sm" busy={modelLoading} onClick={() => void refreshModels()}>Refresh models</NativeButton>);
  }
  if (tab === "Usage") {
    headerActions.push(<NativeButton key="refresh-usage" size="sm" busy={usage.refreshing} onClick={usage.refresh}>Refresh usage</NativeButton>);
  }
  if (tab === "Connections" && family === "opencode") {
    headerActions.push(<NativeButton key="test" size="sm" disabled title="Test connection isn’t available from this service yet">Test connection</NativeButton>);
  }
  if (tab === "Config") {
    headerActions.push(<NativeButton key="reset" size="sm" disabled title="Profile editing isn’t available from this service yet">Reset to Orbyn defaults</NativeButton>);
  }
  headerActions.push(<NativeButton key="recheck" size="sm" busy={checking} onClick={() => void recheck()}>Recheck</NativeButton>);
  if (acts.includes("repair") || repair) {
    headerActions.push(<NativeButton key="repair" size="sm" variant="primary" onClick={() => setDialog("repair")}>Repair Orbyn</NativeButton>);
  }
  if (acts.includes("sign_in")) {
    headerActions.push(<NativeButton key="sign-in" size="sm" variant="primary" onClick={signIn}>Sign in</NativeButton>);
  }

  return (
    <div className="pw-provider">
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">{title}</h2>
      <div className="pw-head">
        <span className="pw-mark" aria-hidden="true">{providerInitials(engine)}</span>
        <p className="pw-head-sub">{subtitle}</p>
        <span className="pw-grow" />
        <TonePill tone={status.tone} label={status.label} />
        <span className="pw-head-actions">{headerActions}</span>
      </div>
      {family !== "claude" ? <EngineHostBanner engineId={family} /> : null}
      <div className="pw-tabs" role="tablist" aria-label="Provider settings">
        {tabs.map((name, index) => {
          const selected = name === tab;
          return (
            <button
              key={name}
              ref={(element) => { tabRefs.current[name] = element; }}
              type="button"
              role="tab"
              id={`pw-tab-${name}`}
              aria-selected={selected}
              aria-controls={`pw-panel-${name}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => selectTab(name)}
              onKeyDown={(event) => onTabKeys(event, index)}
            >
              {name}
            </button>
          );
        })}
      </div>
      <div className="pw-panel" role="tabpanel" id={`pw-panel-${tab}`} aria-labelledby={`pw-tab-${tab}`}>
        {tab === "Runtime" ? (
          <RuntimeArea
            engine={engine}
            record={record}
            models={models}
            matrix={entry}
            checking={checking}
            error={readinessError}
            offline={offline}
            limited={limited}
            status={status}
            onRecheck={() => void recheck()}
            onRefreshModels={() => void refreshModels()}
            onSignIn={signIn}
            onLocate={() => setDialog("locate")}
            onRepair={() => setDialog("repair")}
            onCopyDiagnostics={() => void copyDiagnostics()}
            onAddProvider={onAddProvider}
            onOpenStates={onOpenStates}
            onOpenShared={() => onOpenShared(engine.id)}
            onRemoveAdapter={() => setDialog("remove")}
          />
        ) : null}
        {tab === "Runtime" ? (
          <RuntimeExtras engine={engine} store={store} onRecheck={() => void recheck()} onRemoved={onGone} />
        ) : null}
        {tab === "Connections" ? (
          <ConnectionsArea
            engine={engine}
            engines={engines}
            instances={instances}
            store={store}
            limited={limited}
            offline={offline}
            focusSignInToken={signInFocus}
            onRecheck={() => void recheck()}
            onEditInstance={onEditInstance}
            onAddAccount={onAddAccount}
            onAddProvider={onAddProvider}
            onOpenShared={() => onOpenShared(engine.id)}
            onOpenStates={onOpenStates}
          />
        ) : null}
        {tab === "Models" ? (
          <ModelsArea
            engine={engine}
            engines={engines}
            instances={instances}
            matrix={entry}
            onOpenConnections={() => onTab("Connections")}
            onOpenBehavior={() => onTab("Behavior")}
            onOpenShared={() => onOpenShared(engine.id)}
          />
        ) : null}
        {tab === "Behavior" ? (
          <BehaviorArea
            engine={engine}
            engines={engines}
            instances={instances}
            matrix={entry}
            record={record}
            onOpenModels={() => onTab("Models")}
            onRefreshModels={(accountId) => void refreshModels(accountId)}
            onOpenShared={() => onOpenShared(engine.id)}
            onOpenStates={onOpenStates}
          />
        ) : null}
        {tab === "Config" ? (
          <ConfigArea engine={engine} matrix={entry} onOpenStates={onOpenStates} onOpenShared={() => onOpenShared(engine.id)} />
        ) : null}
        {tab === "Usage" ? (
          <UsageArea engine={engine} matrix={entry} record={record} usage={usage} />
        ) : null}
      </div>
      {dialog === "repair" ? <RepairDialog onClose={() => setDialog(null)} onDone={() => setDialog(null)} onRecheck={recheck} /> : null}
      {dialog === "locate" ? (
        <LocateDialog
          engine={engine}
          record={record}
          onClose={() => setDialog(null)}
          onConnections={() => { setDialog(null); onTab("Connections"); }}
          onAddProvider={() => { setDialog(null); onAddProvider(); }}
          onRecheck={() => { setDialog(null); void recheck(); }}
        />
      ) : null}
      {dialog === "remove" ? (
        <ConfirmDialog
          title={`Remove ${displayName}?`}
          confirmLabel="Remove"
          tone="danger"
          onClose={() => setDialog(null)}
          onConfirm={async () => {
            await api.removeCustomEngine(engine.id);
            await refreshEngines();
            onGone();
          }}
        >
          <p>It leaves Orbyn’s list. Its sign-in and sessions stay with the provider. Existing external installations and user data stay untouched.</p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
