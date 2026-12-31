import { CloudOff, RefreshCw, Search } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { AcpRegistryEntry, EngineStatus, ProviderEntry, ProviderList } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { navigate, routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { Empty, Loading } from "../../../product/ui/states";
import { NativeButton, StatusPill, type StatusPillTone } from "../../../ui/native";
import { addRegistryEntry, api, listRegistry } from "../api";
import { SettingsBanner } from "../rows/SettingsBanner";
import "../engineHost/engineHost.css";
import "./providersUnified.css";
import { InstallProviderButton, MissingProviderRow, ProviderSetupSubline, RegistryProviderRow } from "./AddEngineRows";
import { hasProviderDetail, SUPPORTED_PROVIDER_FAMILIES } from "./providerDetailFamily";
import { LABEL_TEXT, type VisibleProviderLabel } from "./providerLabels";
import { useProviderList } from "./ProviderTable";
import { BackBar, staleRegistryAlert, staleRegistryCaption, useRegistryRetryFocus } from "./ProviderViews";
import { isBuiltinHarness, ORBYN_HARNESS_ENGINE_ID } from "./workspace/providerWorkspaceData";

const EXTRA_LABELS = new Set<VisibleProviderLabel>(["unmanaged", "not_verified", "limited_support"]);

function extraChips(entry: ProviderEntry | undefined) {
  return (entry?.labels ?? [])
    .filter((label): label is VisibleProviderLabel => EXTRA_LABELS.has(label as VisibleProviderLabel))
    .map((label) => (
      <StatusPill key={label} tone="idle" label={LABEL_TEXT[label]} />
    ));
}

function detectedState(engine: EngineStatus, entry?: ProviderEntry): {
  pill: { tone: StatusPillTone; label: string };
  error: string | null;
  note: string | null;
} {
  const startFailed = engine.start_issue?.kind === "failed" || entry?.labels.includes("start_failed");
  if (startFailed) {
    return {
      pill: { tone: "failed", label: "Start failed" },
      error: engine.start_issue?.message ?? entry?.note ?? "Engine failed to start.",
      note: null,
    };
  }
  if (entry?.labels.includes("cant_start")) {
    return {
      pill: { tone: "failed", label: LABEL_TEXT.cant_start },
      error: entry.note ?? engine.problem ?? "Engine cannot start.",
      note: null,
    };
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out" || entry?.labels.includes("signed_out")) {
    return {
      pill: { tone: "waiting", label: "Needs sign-in" },
      error: null,
      note: engine.start_issue?.message ?? entry?.note ?? null,
    };
  }
  if (!engine.installed) {
    return {
      pill: { tone: "idle", label: "Not found" },
      error: null,
      note: entry?.note ?? "Not found on this computer.",
    };
  }
  const foundNote = [
    engine.path ?? null,
    engine.version ?? null,
    entry?.note ?? null,
  ].filter(Boolean).join(" · ") || null;
  return {
    pill: { tone: "done", label: "Found" },
    error: null,
    note: foundNote,
  };
}

const SUPPORTED_FAMILY_IDS = new Set(SUPPORTED_PROVIDER_FAMILIES.map((family) => family.id));

/**
 * Settings › Providers › Add provider: unified view of external detected engines, supported
 * provider families, custom local ACP command, and ACP registry entries.
 */
export function AddProviderView({
  onBack,
  onOpen,
  onAddInstance,
  onAddLocalAcp,
  onOpenRegistry,
  catalogOverride,
}: {
  onBack(): void;
  onOpen(id: string): void;
  onAddInstance?(engine: EngineStatus): void;
  onAddLocalAcp?(): void;
  onOpenRegistry?(): void;
  /** Test seam for passing a pre-built catalog when needed. */
  catalogOverride?: ProviderList | null;
}) {
  const [query, setQuery] = useState("");
  const [installingIds, setInstallingIds] = useState<ReadonlySet<string>>(() => new Set());
  const installingRef = useRef(new Set<string>());
  const [installErrors, setInstallErrors] = useState<Record<string, string>>({});
  const [recheckError, setRecheckError] = useState<string | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const recheckingRef = useRef(false);
  const registryReloadingRef = useRef(false);
  const registryStaleId = useId();
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const offline = useConnection((state) => state.offline);
  const remote = useConnection((state) => state.remote);
  const enginesData = useWorkspace((state) => state.engines.data) ?? [];
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const baseEngines = enginesData.filter((engine) => !engine.instance_of && !isBuiltinHarness(engine));
  const baseEngineIds = new Set(baseEngines.map((engine) => engine.id));
  const { catalog: fetchedCatalog, reload: reloadCatalog } = useProviderList(enginesData);
  const catalog = catalogOverride !== undefined ? catalogOverride : fetchedCatalog;

  const registryLoadedAt = useRef<number | null>(null);
  const registry = useAsync("add-provider-registry", async (signal) => {
    const entries = await listRegistry("", signal);
    registryLoadedAt.current = Date.now();
    return entries;
  }, { keep: true });

  const needle = query.trim().toLowerCase();
  const matchesNeedle = (text: string) => needle === "" || text.toLowerCase().includes(needle);

  const catalogById = new Map<string, ProviderEntry>();
  for (const entry of catalog?.providers ?? []) {
    catalogById.set(entry.id, entry);
  }

  const nonPlannedCatalog = (id: string) => {
    const entry = catalogById.get(id);
    if (!entry || entry.group === "planned" || entry.labels.includes("planned")) return undefined;
    return entry;
  };

  const detectedEngines = baseEngines.filter((engine) => {
    const entry = catalogById.get(engine.id);
    return matchesNeedle(`${engine.name} ${engine.id} ${entry?.note ?? ""} ${engine.path ?? ""}`);
  });

  const missingFamilies = SUPPORTED_PROVIDER_FAMILIES.flatMap((family) => {
    if (family.id === "acp" || baseEngineIds.has(family.id)) return [];
    const catalogEntry = nonPlannedCatalog(family.id);
    const name = catalogEntry?.name ?? family.name;
    const note = catalogEntry?.note ?? family.description;
    if (!matchesNeedle(`${name} ${family.name} ${family.id} ${family.description} ${note}`)) return [];
    return [{ family, catalogEntry, name, note }];
  });

  const acpFamily = SUPPORTED_PROVIDER_FAMILIES.find((family) => family.id === "acp");
  const showLocalAcp =
    Boolean(acpFamily)
    && !baseEngineIds.has("acp")
    && matchesNeedle("acp custom local acp command custom local command run a program you point to runs a program you point to that speaks acp custom agent client protocol command");

  const extraCatalogRows = (catalog?.providers ?? []).filter(
    (entry) =>
      entry.id !== ORBYN_HARNESS_ENGINE_ID
      && !entry.registered
      && entry.group !== "planned"
      && !entry.labels.includes("planned")
      && !baseEngineIds.has(entry.id)
      && !SUPPORTED_FAMILY_IDS.has(entry.id)
      && matchesNeedle(`${entry.name} ${entry.id} ${entry.note ?? ""}`),
  );

  const registryEntries = (registry.data ?? []).filter((entry) =>
    matchesNeedle(`${entry.name} ${entry.id} ${entry.description}`),
  );

  const { reload: reloadRegistryAsync, refreshing: registryRefreshing } = registry;
  const reloadRegistry = useCallback(async () => {
    if (recheckingRef.current || registryReloadingRef.current || registryRefreshing) return;
    registryReloadingRef.current = true;
    try { await reloadRegistryAsync(); } finally { registryReloadingRef.current = false; }
  }, [reloadRegistryAsync, registryRefreshing]);

  const recheck = async () => {
    if (recheckingRef.current || registryReloadingRef.current || registry.refreshing) return;
    recheckingRef.current = true;
    setRechecking(true);
    setRecheckError(null);
    try {
      await api.refreshEngines();
      await refreshEngines();
      if (!mounted.current) return;
      await reloadCatalog();
      if (!mounted.current) return;
      await registry.reload();
    } catch (failure) {
      if (mounted.current) setRecheckError(toFailure(failure).message);
    } finally {
      recheckingRef.current = false;
      if (mounted.current) setRechecking(false);
    }
  };

  const isRegistryError = !offline && registry.status === "error";
  const hasStaleRegistry = isRegistryError && registry.data !== null;
  const refreshBusy = rechecking || registry.refreshing;
  const { refreshProps: recheckFocusProps, retryProps: retryFocusProps } = useRegistryRetryFocus({
    isError: isRegistryError, busy: refreshBusy, error: registry.error,
    onRetry: () => { void reloadRegistry(); }, onRefresh: () => { void recheck(); },
  });

  const runInstall = async (key: string, action: () => Promise<unknown>) => {
    if (offline || installingRef.current.size > 0) return;
    installingRef.current.add(key);
    setInstallingIds(new Set(installingRef.current));
    setInstallErrors((prev) => {
      if (!(key in prev)) return prev;
      const next = { ...prev };
      delete next[key];
      return next;
    });
    try {
      await action();
      await refreshEngines();
      if (!mounted.current) return;
      await reloadCatalog();
      if (!mounted.current) return;
      registry.reload();
    } catch (failure) {
      if (!mounted.current) return;
      const message = toFailure(failure).message;
      setInstallErrors((prev) => ({ ...prev, [key]: message }));
    } finally {
      installingRef.current.delete(key);
      if (mounted.current) setInstallingIds(new Set(installingRef.current));
    }
  };

  const install = (entry: AcpRegistryEntry) =>
    runInstall(entry.id, () => addRegistryEntry(entry.id, entry.installable[0]));

  const installProvider = (id: string) =>
    runInstall(`provider:${id}`, () => api.installEngine(id));

  const hasProviderRows =
    detectedEngines.length > 0
    || missingFamilies.length > 0
    || showLocalAcp
    || extraCatalogRows.length > 0;

  const showHarnessLink =
    needle === ""
    || matchesNeedle("orbyn harness direct api keys local model servers openai anthropic deepseek gemini openrouter ollama custom endpoint");

  const hasTableRows = hasProviderRows || registryEntries.length > 0;
  const hasAny = hasTableRows || showHarnessLink;
  const harnessHref = routeHref({ name: "settings", section: "providers", row: "harness-providers" });

  return (
    <>
      <BackBar title="Add provider" onBack={onBack}>
        <NativeButton size="sm" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} busy={refreshBusy} {...recheckFocusProps}>
          Recheck
        </NativeButton>
      </BackBar>

      <label className="set-find">
        <Search size={13} aria-hidden />
        <input
          aria-label="Search providers"
          placeholder="Search providers or ACP agents"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
      </label>

      {offline ? (
        <SettingsBanner icon={<CloudOff size={16} aria-hidden />}>
          You’re offline. Detected engines and install states reflect the last check.
        </SettingsBanner>
      ) : null}

      {recheckError ? (
        <SettingsBanner tone="err">{recheckError}</SettingsBanner>
      ) : null}

      {isRegistryError ? (
        <SettingsBanner
          tone="err"
          actions={<NativeButton size="sm" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} busy={refreshBusy} {...retryFocusProps}>Retry</NativeButton>}
        >
          {hasStaleRegistry
            ? staleRegistryAlert("Couldn’t refresh the ACP registry.", registry.error?.message, registryLoadedAt.current)
            : `Couldn’t load the ACP registry. ${registry.error?.message ?? ""}`.trim()}
        </SettingsBanner>
      ) : null}

      {registry.status === "loading" && !hasAny ? (
        <Loading label="Loading providers" rows={4} />
      ) : !hasAny ? (
        needle ? (
          <Empty title={`No provider matches “${query.trim()}”`}>
            <p>Check the spelling or clear the search.</p>
          </Empty>
        ) : (
          <Empty title="No providers available" />
        )
      ) : (
        <>
          {hasTableRows ? (
            <div className="set-tbl eh-table" role="table" aria-label="Add provider">
          {hasProviderRows ? (
            <div role="rowgroup" aria-label="Providers">
              <div role="row" className="set-grp-row">
                <span role="rowheader" className="set-grp">Providers</span>
              </div>
              {detectedEngines.map((engine) => {
                const entry = catalogById.get(engine.id);
                const state = detectedState(engine, entry);
                const installCommand = !engine.installed
                  ? (engine.install_command ?? entry?.install_command ?? catalog?.install_commands?.[engine.id] ?? null)
                  : null;
                const installError = installErrors[`provider:${engine.id}`];
                const openable = hasProviderDetail(engine) && (entry?.openable ?? true);
                const canAddInstance = Boolean(onAddInstance) && engine.installed && (engine.tier === "native" || engine.tier === "acp");
                return (
                  <div key={engine.id} role="row" className="set-tr">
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
                        <span className="name">{engine.name}</span>
                      </span>
                      {(engine.instance_of ?? engine.id) === "deepseek" ? (
                        <>
                          <br />
                          <span className="sub mono" title="DeepSeek Harness (dsh) over ACP">dsh · ACP</span>
                        </>
                      ) : null}
                      {installError ? (
                        <>
                          <br />
                          <span className="sub field-error" role="alert">{installError}</span>
                        </>
                      ) : state.error ? (
                        <>
                          <br />
                          <span className="sub field-error" role="alert">{state.error}</span>
                        </>
                      ) : state.note ? (
                        <>
                          <br />
                          <span className="sub">{state.note}</span>
                        </>
                      ) : null}
                      {engine.sign_in_command && state.pill.label === "Needs sign-in" ? (
                        <>
                          <br />
                          <span className="mono t3">{engine.sign_in_command}</span>
                        </>
                      ) : null}
                      {!engine.installed && !installError && !state.error ? (
                        <ProviderSetupSubline id={engine.instance_of ?? engine.id} />
                      ) : null}
                    </span>
                    <span role="cell" className="eh-chips">
                      {installError ? (
                        <StatusPill tone="failed" label="Error" />
                      ) : (
                        <StatusPill tone={state.pill.tone} label={state.pill.label} />
                      )}
                      {extraChips(entry)}
                    </span>
                    <span role="cell" className="row-actions prov-add-actions">
                      {installCommand ? (
                        <InstallProviderButton
                          id={engine.id}
                          name={engine.name}
                          command={installCommand}
                          installingIds={installingIds}
                          offline={offline}
                          remote={remote}
                          onInstall={(id) => void installProvider(id)}
                        />
                      ) : null}
                      {openable ? (
                        <NativeButton size="sm" aria-label={`Open ${engine.name}`} onClick={() => onOpen(engine.id)}>Open</NativeButton>
                      ) : null}
                      {canAddInstance ? (
                        <NativeButton
                          size="sm"
                          aria-label={`Add instance for ${engine.name}`}
                          onClick={() => onAddInstance?.(engine)}
                        >
                          Add instance
                        </NativeButton>
                      ) : null}
                      {!installCommand && !openable && !canAddInstance ? (
                        <NativeButton
                          size="sm"
                          variant="ghost"
                          aria-label={`Recheck ${engine.name}`}
                          busy={refreshBusy}
                          onClick={() => void recheck()}
                        >
                          Recheck
                        </NativeButton>
                      ) : null}
                    </span>
                  </div>
                );
              })}
              {missingFamilies.map(({ family, catalogEntry, name, note }) => {
                const installCommand = catalogEntry?.install_command ?? catalog?.install_commands?.[family.id] ?? null;
                const installError = installErrors[`provider:${family.id}`];
                const isCantStart = catalogEntry?.labels.includes("cant_start") ?? false;
                return (
                  <MissingProviderRow
                    key={family.id}
                    id={family.id}
                    name={name}
                    note={note}
                    isCantStart={isCantStart}
                    emptyLabel="Not installed"
                    installCommand={installCommand}
                    installError={installError}
                    installingIds={installingIds}
                    offline={offline}
                    remote={remote}
                    onInstall={(id) => void installProvider(id)}
                    onRecheck={() => void recheck()}
                    rechecking={refreshBusy}
                  />
                );
              })}
              {showLocalAcp ? (
                <div key="acp" role="row" className="set-tr">
                  <span role="cell">
                    <span className="set-mark set-mark-logo" title="Custom local ACP command">
                      <ProviderLogo provider="custom" size={16} decorative />
                    </span>
                  </span>
                  <span role="cell">
                    <span className="name">Custom local ACP command</span>
                    <br />
                    <span className="sub">Runs a program you point to that speaks ACP</span>
                  </span>
                  <span role="cell" className="eh-chips">
                    <StatusPill tone="idle" label="Custom" />
                  </span>
                  <span role="cell" className="row-actions prov-add-actions">
                    {onAddLocalAcp ? (
                      <NativeButton size="sm" onClick={onAddLocalAcp}>Add custom command</NativeButton>
                    ) : null}
                  </span>
                </div>
              ) : null}
              {extraCatalogRows.map((entry) => (
                <MissingProviderRow
                  key={entry.id}
                  id={entry.id}
                  name={entry.name}
                  note={entry.note ?? null}
                  isCantStart={entry.labels.includes("cant_start")}
                  emptyLabel={LABEL_TEXT.not_found}
                  installCommand={entry.install_command ?? catalog?.install_commands?.[entry.id] ?? null}
                  installError={installErrors[`provider:${entry.id}`]}
                  installingIds={installingIds}
                  offline={offline}
                  remote={remote}
                  onInstall={(id) => void installProvider(id)}
                  onRecheck={() => void recheck()}
                  rechecking={refreshBusy}
                />
              ))}
            </div>
          ) : null}

          {registryEntries.length > 0 ? (
            <div role="rowgroup" aria-label="ACP registry" aria-describedby={hasStaleRegistry ? registryStaleId : undefined}>
              <div role="row" className="set-grp-row prov-grp-row">
                <span role="rowheader" className="set-grp">ACP registry</span>
                {onOpenRegistry ? (
                  <span role="cell" className="prov-grp-action">
                    <NativeButton size="sm" variant="ghost" onClick={onOpenRegistry}>
                      Manage registry…
                    </NativeButton>
                  </span>
                ) : null}
              </div>
              {hasStaleRegistry ? (
                <div role="row" className="set-grp-row">
                  <span id={registryStaleId} role="cell" className="t3">{staleRegistryCaption(registryLoadedAt.current)}</span>
                </div>
              ) : null}
              {registryEntries.map((entry) => {
                const linked = entry.engine ? enginesData.find((engine) => engine.id === entry.engine) : undefined;
                const linkedCatalog = linked ? catalogById.get(linked.id) : undefined;
                const linkedState = linked ? detectedState(linked, linkedCatalog) : null;
                const linkedOpenable = Boolean(linked && hasProviderDetail(linked) && (linkedCatalog?.openable ?? true));
                return (
                  <RegistryProviderRow
                    key={entry.id}
                    entry={entry}
                    linked={linked}
                    linkedState={linkedState}
                    linkedOpenable={linkedOpenable}
                    installingIds={installingIds}
                    installError={installErrors[entry.id]}
                    offline={offline}
                    onInstall={(target) => void install(target)}
                    onOpen={onOpen}
                    onOpenRegistry={onOpenRegistry}
                  />
                );
              })}
            </div>
          ) : null}

            </div>
          ) : null}
          {showHarnessLink ? (
            <p className="prov-harness-note">
              Looking for direct API keys or local model servers?{" "}
              <a
                className="prov-harness-link"
                href={harnessHref}
                onClick={(event) => {
                  if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
                    event.preventDefault();
                    navigate({ name: "settings", section: "providers", row: "harness-providers" });
                  }
                }}
              >
                Configure Orbyn Harness
              </a>
              .
            </p>
          ) : null}
        </>
      )}
    </>
  );
}
