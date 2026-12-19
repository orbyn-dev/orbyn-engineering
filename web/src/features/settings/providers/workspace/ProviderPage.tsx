/** One selected harness: header, tabs, area content and the locate/remove dialogs (frames provider-*). */
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode, type RefObject } from "react";
import { EngineHostBanner } from "../../engineHost/HostCard";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { NativeButton } from "../../../../ui/native";
import type { EngineStatus } from "../../../../api/types";
import type { ProviderExecutableView } from "../../../../generated/ProviderExecutableView";
import { useAsync } from "../../../../lib/useAsync";
import { useEngineCapabilities } from "../../../../product/engines/readiness";
import { useEngineModels, useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { BehaviorArea } from "./areas/providerBehaviorArea";
import { ConfigArea } from "./areas/providerConfigArea";
import { ConnectionsArea } from "./areas/providerConnectionsArea";
import { ModelsArea } from "./areas/providerModelsArea";
import { ExecutableNotice, LocateDialog } from "./providerExecutable";
import { RuntimeArea } from "./providerRuntimeArea";
import { RuntimeExtras } from "./providerRuntimeExtras";
import { UsageArea } from "./areas/providerUsageArea";
import { Mark, TonePill } from "./providerReadinessUi";
import {
  LIMITED_TABS, PROVIDER_TABS, displayedActions, familyOf, isCustomAdapter,
  readinessStatus, shortenHome, useProviderUsage, useReadiness,
  useHostOsText, localServiceOnLabel, type ProviderTab,
} from "./providerWorkspaceData";
import type { ProviderInstanceRecord } from "../providerInstanceData";
import type { InstanceStore } from "../ProviderInstances";

const AREA_TITLE: Record<ProviderTab, string> = {
  Runtime: "", Connections: "Connections", Models: "Models", Behavior: "Behavior", Config: "Config", Usage: "Usage",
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
  /** A recoverable setup card can open the existing Locate executable dialog directly. */
  initialDialog?: "locate" | null;
  onTab(tab: ProviderTab): void;
  headingRef: RefObject<HTMLHeadingElement | null>;
  onAddProvider(): void;
  onEditInstance(id: string): void;
  onAddAccount(driver: string): void;
  onOpenStates(): void;
  onOpenShared(id?: string): void;
  onGone(): void;
}

export function ProviderPage(props: ProviderPageProps) {
  const {
    engines, engine, instances, store, offline, tab, signInToken, initialDialog, onTab, headingRef, onAddProvider, onEditInstance, onAddAccount,
    onOpenStates, onOpenShared, onGone,
  } = props;
  const { record, checking, error: readinessError, refresh } = useReadiness(engine);
  const { entry } = useEngineCapabilities(engine.id);
  const models = useEngineModels(engine.id);
  const executable = useAsync<ProviderExecutableView>(
    `provider-executable:${engine.id}`,
    (signal) => api.providerExecutable(engine.id, signal),
    { fresh: true },
  );
  const executableChanged = () => { executable.reload(); void refreshEngines(); void recheck(); };
  const limited = isCustomAdapter(engine);
  const family = familyOf(engine);
  const status = readinessStatus(record, { limited, loading: checking && !record, error: readinessError !== null, offline, engine });
  const displayName = engine.name;
  const localServiceOn = localServiceOnLabel(useHostOsText());
  const title = `${displayName}${tab === "Runtime" ? "" : ` · ${AREA_TITLE[tab]}`}`;
  const tabs = limited ? LIMITED_TABS : PROVIDER_TABS;
  const usage = useProviderUsage(engine, tab === "Usage");
  const [dialog, setDialog] = useState<"locate" | "remove" | null>(initialDialog ?? null);
  const [localSignIn, setLocalSignIn] = useState(0);
  const signInFocus = signInToken + localSignIn;
  useEffect(() => { if (tab !== "Connections") setLocalSignIn(0); }, [tab]);
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const lastEngineSync = useRef("");
  // Recheck can observe an installation or sign-in finished elsewhere; read the engine list again so the header and actions match.
  useEffect(() => {
    if (!record) return;
    const key = `${record.first_failing_step ?? "ready"}:${record.runtime.path ?? ""}:${record.runtime.version ?? ""}:${record.account ?? ""}`;
    if (lastEngineSync.current === key) return;
    lastEngineSync.current = key;
    void refreshEngines();
  }, [record, refreshEngines]);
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

  const runtimeKind = family === "opencode" ? "External server" : "External CLI";
  const version = engine.version ?? record?.runtime.version;
  const path = record?.runtime.path ?? engine.path;
  let subtitle: string;
  if (limited) {
    subtitle = ["Custom ACP", `${engine.name === "Custom adapter" ? engine.id : engine.name}${version ? ` ${version}` : ""}`, "external", engine.support === "unknown" ? "untested" : engine.support].join(" · ");
  } else if (family === "antigravity" && path) {
    subtitle = `External CLI · ${shortenHome(path)}${version ? ` · v${version}` : ""}`;
  } else {
    subtitle = [runtimeKind, version ?? "version unknown", record && record.host !== "local" ? record.host : localServiceOn].join(" · ");
  }

  const headerActions: ReactNode[] = [];
  if (acts.includes("locate_executable")) {
    headerActions.push(<NativeButton key="locate" size="sm" onClick={() => setDialog("locate")}>Locate executable</NativeButton>);
  }
  if (!limited && canModels && (tab === "Runtime" || tab === "Models")) {
    headerActions.push(<NativeButton key="refresh" size="sm" busy={modelLoading} onClick={() => void refreshModels()}>Refresh models</NativeButton>);
  }
  if (tab === "Usage") {
    headerActions.push(<NativeButton key="refresh-usage" size="sm" busy={usage.refreshing} onClick={usage.refresh}>Refresh usage</NativeButton>);
  }
  headerActions.push(<NativeButton key="recheck" size="sm" busy={checking} onClick={() => void recheck()}>Recheck</NativeButton>);
  if (acts.includes("sign_in")) {
    headerActions.push(<NativeButton key="sign-in" size="sm" variant="primary" onClick={signIn}>Sign in</NativeButton>);
  }

  return (
    <div className="pw-provider">
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">{title}</h2>
      <div className="pw-head">
        <Mark engine={engine} />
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
          <ExecutableNotice engine={engine} view={executable.data} loading={executable.status === "loading"} error={executable.error?.message ?? null} onLocate={() => setDialog("locate")} />
        ) : null}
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
            onOpenConfig={() => onTab("Config")}
          />
        ) : null}
        {tab === "Config" ? (
          <ConfigArea engine={engine} engines={engines} matrix={entry} onOpenStates={onOpenStates} onOpenShared={() => onOpenShared(engine.id)} />
        ) : null}
        {tab === "Usage" ? (
          <UsageArea engine={engine} matrix={entry} record={record} usage={usage} />
        ) : null}
      </div>
      {dialog === "locate" ? (
        <LocateDialog
          engine={engine}
          view={executable.data}
          loading={executable.status === "loading"}
          onClose={() => setDialog(null)}
          onChanged={executableChanged}
          onRecheck={() => void recheck()}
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
