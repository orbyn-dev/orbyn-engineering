/** One selected harness: back header, 3 tabs (Account & Connection, Models, Advanced), and executable dialog. */
import { ArrowLeft } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode, type RefObject } from "react";
import { EngineHostBanner } from "../../engineHost/HostCard";
import { NativeButton } from "../../../../ui/native";
import type { EngineStatus } from "../../../../api/types";
import type { ProviderExecutableView } from "../../../../generated/ProviderExecutableView";
import { useAsync } from "../../../../lib/useAsync";
import { useEngineCapabilities } from "../../../../product/engines/readiness";
import { useEngineModels, useModelStore } from "../../../../product/state/modelStore";
import { routeHref } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { BehaviorArea } from "./areas/providerBehaviorArea";
import { ConfigArea } from "./areas/providerConfigArea";
import { ConnectionsArea } from "./areas/providerConnectionsArea";
import { ModelsArea } from "./areas/providerModelsArea";
import { ExecutableNotice, LocateDialog } from "./providerExecutable";
import { RuntimeArea } from "./providerRuntimeArea";
import { RuntimeExtras } from "./providerRuntimeExtras";
import { Mark, TonePill } from "./providerReadinessUi";
import {
  LIMITED_TABS, PROVIDER_TABS, TAB_SLUGS, displayedActions, familyOf, isCustomAdapter,
  readinessStatus, shortenHome, useReadiness,
  useHostOsText, localServiceOnLabel, type ProviderTab,
} from "./providerWorkspaceData";
import type { ProviderInstanceRecord } from "../providerInstanceData";
import type { InstanceStore } from "../ProviderInstances";

const AREA_TITLE: Record<ProviderTab, string> = {
  "Account & Connection": "",
  Models: "Models",
  Advanced: "Advanced",
};

export interface ProviderPageProps {
  engines: readonly EngineStatus[];
  engine: EngineStatus;
  instances: readonly ProviderInstanceRecord[];
  store: InstanceStore;
  offline: boolean;
  tab: ProviderTab;
  /** Incremented by the workspace when a quick-fix action asks to land on the sign-in controls. */
  signInToken: number;
  /** A quick-fix Locate action can open the existing Locate executable dialog directly. */
  initialDialog?: "locate" | null;
  onTab(tab: ProviderTab): void;
  onBack(): void;
  headingRef: RefObject<HTMLHeadingElement | null>;
  onAddProvider(): void;
  onEditInstance(id: string): void;
  onAddAccount(driver: string): void;
  onGone(): void;
}

const isUsableFocusTarget = (element: HTMLElement | null | undefined): element is HTMLElement =>
  Boolean(element && element.isConnected && !element.matches(":disabled") && !element.closest("[inert], [hidden]"));

export function ProviderPage(props: ProviderPageProps) {
  const {
    engines, engine, instances, store, offline, tab, signInToken, initialDialog, onTab, onBack, headingRef,
    onAddProvider, onEditInstance, onAddAccount, onGone,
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
  const tabs = limited ? LIMITED_TABS : PROVIDER_TABS;
  const activeTab: ProviderTab = tabs.includes(tab) ? tab : tabs[0]!;
  const activeSlug = TAB_SLUGS[activeTab];
  const title = `${displayName}${AREA_TITLE[activeTab] ? ` · ${AREA_TITLE[activeTab]}` : ""}`;
  const [dialog, setDialog] = useState<"locate" | null>(initialDialog ?? null);
  const [localSignIn, setLocalSignIn] = useState(0);
  const [rechecking, setRechecking] = useState(false);
  const signInFocus = signInToken + localSignIn;
  useEffect(() => { if (activeTab !== "Account & Connection") setLocalSignIn(0); }, [activeTab]);
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const backBtnRef = useRef<HTMLButtonElement | null>(null);
  const locateBtnRef = useRef<HTMLButtonElement | null>(null);
  const recheckBtnRef = useRef<HTMLButtonElement | null>(null);
  const recheckOriginRef = useRef<HTMLElement | null>(null);
  const wasRecheckBusyRef = useRef(false);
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
  const recheckBusy = checking || rechecking;

  useEffect(() => {
    const done = wasRecheckBusyRef.current && !recheckBusy;
    wasRecheckBusyRef.current = recheckBusy;
    const origin = done ? recheckOriginRef.current : null;
    if (!origin) return;
    recheckOriginRef.current = null;
    const active = document.activeElement;
    if (document.querySelector("dialog[open]") || (active && active !== document.body && active !== document.documentElement && active !== origin)) return;
    (isUsableFocusTarget(origin) ? origin : [recheckBtnRef.current, backBtnRef.current, headingRef.current].find(isUsableFocusTarget))?.focus();
  }, [recheckBusy, headingRef]);

  const locateFallbackFocus = () =>
    [locateBtnRef.current, recheckBtnRef.current, tabRefs.current[activeTab], backBtnRef.current, headingRef.current].find(isUsableFocusTarget) ?? null;

  const recheck = async (userInitiated = false) => {
    const active = userInitiated ? document.activeElement : null;
    if (active instanceof HTMLElement && active !== document.body && active !== document.documentElement && !active.closest("dialog[open]")) recheckOriginRef.current = active;
    setRechecking(true);
    try {
      await refreshEngines();
      refresh();
      void useModelStore.getState().revalidate(engine.id).catch(() => undefined);
    } finally { setRechecking(false); }
  };
  const refreshModels = async (accountId = engine.id) => {
    await useModelStore.getState().reload(accountId);
    if (accountId === engine.id) { await refreshEngines(); refresh(); }
  };
  const signIn = () => {
    if (activeTab === "Account & Connection") setLocalSignIn((value) => value + 1);
    else { onTab("Account & Connection"); setLocalSignIn(1); }
  };
  const moveTab = (next: ProviderTab) => {
    onTab(next);
    tabRefs.current[next]?.focus();
  };
  const onTabKeys = (event: ReactKeyboardEvent<HTMLButtonElement>, index: number) => {
    const keys = ["ArrowRight", "ArrowLeft", "Home", "End"];
    if (!keys.includes(event.key)) return;
    event.preventDefault();
    const at = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length;
    const next = tabs[at];
    if (next) moveTab(next);
  };

  const runtimeKind = family === "opencode" ? "Local CLI or external server" : "External CLI";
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

  const headerActions: ReactNode[] = [
    <a key="usage" className="native-btn native-btn-ghost native-btn-sm pw-usage-link" href={routeHref({ name: "usage" })}>
      View usage &amp; limits →
    </a>,
  ];
  if (acts.includes("locate_executable")) {
    headerActions.push(<NativeButton key="locate" ref={locateBtnRef} size="sm" onClick={() => setDialog("locate")}>Locate executable</NativeButton>);
  }
  if (!limited && canModels && (activeTab === "Models" || activeTab === "Advanced")) {
    headerActions.push(<NativeButton key="refresh" size="sm" busy={modelLoading} onClick={() => void refreshModels()}>Refresh models</NativeButton>);
  }
  headerActions.push(<NativeButton key="recheck" ref={recheckBtnRef} size="sm" busy={recheckBusy} onClick={() => void recheck(true)}>Recheck</NativeButton>);
  if (acts.includes("sign_in")) {
    headerActions.push(<NativeButton key="sign-in" size="sm" variant="primary" onClick={signIn}>Sign in</NativeButton>);
  }

  return (
    <div className="pw-provider" data-provider-detail={engine.id}>
      <div className="pw-back-bar">
        <button ref={backBtnRef} type="button" className="pw-back-btn" onClick={onBack}>
          <ArrowLeft size={14} strokeWidth={1.75} aria-hidden />
          <span>All providers</span>
        </button>
      </div>
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">{title}</h2>
      <div className="pw-head">
        <Mark engine={engine} />
        <p className="pw-head-sub">{subtitle}</p>
        <span className="pw-grow" />
        <TonePill tone={status.tone} label={status.label} />
        <span className="pw-head-actions">{headerActions}</span>
      </div>
      {family !== "claude" ? <EngineHostBanner engineId={family} /> : null}
      <div className="pw-tabs" role="tablist" aria-label="Provider settings" data-provider-tabs={tabs.length}>
        {tabs.map((name, index) => {
          const selected = name === activeTab;
          const slug = TAB_SLUGS[name];
          return (
            <button
              key={name}
              ref={(element) => { tabRefs.current[name] = element; }}
              type="button"
              role="tab"
              id={`pw-tab-${slug}`}
              aria-selected={selected}
              aria-controls={`pw-panel-${slug}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => onTab(name)}
              onKeyDown={(event) => onTabKeys(event, index)}
            >
              {name}
            </button>
          );
        })}
      </div>
      <div className="pw-panel" role="tabpanel" id={`pw-panel-${activeSlug}`} aria-labelledby={`pw-tab-${activeSlug}`}>
        {activeTab === "Account & Connection" ? (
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
          />
        ) : null}
        {activeTab === "Models" ? (
          <ModelsArea
            engine={engine}
            engines={engines}
            instances={instances}
            matrix={entry}
            onOpenConnections={() => onTab("Account & Connection")}
            onOpenBehavior={() => onTab("Advanced")}
          />
        ) : null}
        {activeTab === "Advanced" ? (
          <div className="pw-advanced">
            <ExecutableNotice engine={engine} view={executable.data} loading={executable.status === "loading"} error={executable.error?.message ?? null} onLocate={() => setDialog("locate")} />
            <RuntimeArea
              engine={engine}
              record={record}
              models={models}
              matrix={entry}
              checking={recheckBusy}
              error={readinessError}
              offline={offline}
              limited={limited}
              status={status}
              onRecheck={() => void recheck(true)}
              onRefreshModels={() => void refreshModels()}
              onSignIn={signIn}
              onLocate={() => setDialog("locate")}
            />
            <RuntimeExtras engine={engine} store={store} onRecheck={() => void recheck()} onRemoved={onGone} />
            {!limited ? (
              <>
                <section className="pw-advanced-section" aria-label="Account default behavior">
                  <BehaviorArea
                    engine={engine}
                    engines={engines}
                    instances={instances}
                    matrix={entry}
                    record={record}
                    onOpenModels={() => onTab("Models")}
                    onRefreshModels={(accountId) => void refreshModels(accountId)}
                  />
                </section>
                <section className="pw-advanced-section" aria-label="Profile configuration">
                  <ConfigArea engine={engine} engines={engines} />
                </section>
              </>
            ) : null}
          </div>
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
          fallbackFocus={locateFallbackFocus}
        />
      ) : null}
    </div>
  );
}
