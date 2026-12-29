import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { EngineStatus } from "../../../api/types";
import type { ProviderInstance } from "../../../generated/ProviderInstance";
import { isOrbynHarnessEngine } from "../../../product/engines/harnessModel";
import { toFailure } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { canonicalSettingsSection, navigate, useRoute } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { ConfirmDialog } from "../../../ui/Dialog";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { settingsLabel } from "../settingsSearch";
import { ErrorState, Loading } from "../../../product/ui/states";
import { InstanceEditor, useProviderInstances } from "./ProviderInstances";
import { AcpRegistryView } from "./AcpRegistry";
import { AddProviderView } from "./AddEngineView";
import { useProviderList } from "./ProviderTable";
import { ProviderWorkspace } from "./workspace/ProviderWorkspace";
import { isBuiltinHarness } from "./workspace/providerWorkspaceData";
import { clearProviderDrafts } from "./workspace/state/providerDrafts";
import { SettingsBanner } from "../rows/SettingsBanner";
import { followEngineUpdates } from "./engineUpdates";
import { skippedNoInstaller, UpdateAllFacts, UpdateAllView } from "./UpdateAll";

const POLL_WHILE_UPDATING_MS = 1500;

/** An engine the service's update-all takes: owned, newer, not an instance, no signed warning. */
function wantsUpdate(engine: EngineStatus) {
  return !engine.instance_of && !!engine.update_command && !engine.compatibility
    && engine.latest !== null && engine.latest !== engine.version;
}

type View = { page: "list" } | { page: "registry"; returnTo: "list" | "add-provider" } | { page: "add-provider" };

export function ProvidersSection({ onSubViewChange }: { onSubViewChange?(inSubView: boolean): void } = {}) {
  const route = useRoute();
  const isProvidersRoute = route.name === "settings" && canonicalSettingsSection(route.section) === "providers";
  const routeView = isProvidersRoute ? route.providerView : undefined;
  const routeProvider = isProvidersRoute ? route.provider : undefined;
  const engines = useWorkspace((state) => state.engines);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const store = useProviderInstances();
  const offline = useConnection((state) => state.offline);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const externalEngines = (engines.data ?? []).filter((engine) => !isBuiltinHarness(engine));
  const updating = externalEngines.some((engine) => engine.updating);
  const updatable = externalEngines.filter(wantsUpdate);
  const [confirmingAll, setConfirmingAll] = useState(false);
  const [updatingAll, setUpdatingAll] = useState<EngineStatus[] | null>(null);
  const [view, setView] = useState<View>(() =>
    routeView === "add-provider"
      ? { page: "add-provider" }
      : routeView === "registry"
        ? { page: "registry", returnTo: "list" }
        : { page: "list" },
  );
  const [selectedProviderId, setSelectedProviderId] = useState<string | null>(() => (
    !routeView && routeProvider && !isOrbynHarnessEngine(routeProvider) ? routeProvider : null
  ));
  // Keyboard continuity for in-place views: keep a focus-return stack so Back and Escape return
  // focus to each view's trigger (list -> Add provider -> ACP registry -> Add provider -> list),
  // and move focus into newly opened views instead of leaving it on body.
  const viewRoot = useRef<HTMLDivElement | null>(null);
  const openerStack = useRef<string[]>([]);
  const navDirection = useRef<"push" | "pop">("push");
  const syncProvidersHash = useCallback((next: { providerView?: "add-provider" | "registry"; provider?: string }) => {
    if (!isProvidersRoute) return;
    navigate({
      name: "settings",
      section: "providers",
      ...(next.providerView ? { providerView: next.providerView } : {}),
      ...(!next.providerView && next.provider ? { provider: next.provider } : {}),
    });
  }, [isProvidersRoute]);

  const openView = (next: View) => {
    const active = document.activeElement;
    const label = active instanceof HTMLElement
      ? (active.getAttribute("aria-label") ?? active.textContent ?? "").trim()
      : "";
    openerStack.current.push(label);
    navDirection.current = "push";
    setSelectedProviderId(null);
    setView(next);
    syncProvidersHash(next.page === "list" ? {} : { providerView: next.page });
  };
  const goBack = () => {
    navDirection.current = "pop";
    const next: View = view.page === "registry" ? { page: view.returnTo } : { page: "list" };
    setView(next);
    syncProvidersHash(next.page === "list" ? {} : { providerView: next.page });
  };
  const handleProviderChange = useCallback((id: string | null) => {
    if (isOrbynHarnessEngine(id)) {
      setSelectedProviderId(null);
      syncProvidersHash({});
      document.getElementById("harness-providers")?.scrollIntoView?.({ block: "start" });
      return;
    }
    setSelectedProviderId(id);
    syncProvidersHash(id ? { provider: id } : {});
  }, [syncProvidersHash]);
  const openProviderFromAdd = (id: string) => {
    if (isOrbynHarnessEngine(id)) {
      setSelectedProviderId(null);
      setView({ page: "list" });
      syncProvidersHash({});
      requestAnimationFrame(() => document.getElementById("harness-providers")?.scrollIntoView?.({ block: "start" }));
      return;
    }
    openerStack.current.length = 0;
    navDirection.current = "push";
    setSelectedProviderId(id);
    setView({ page: "list" });
    syncProvidersHash({ provider: id });
  };

  // Sync sub-views when URL hash changes (e.g. clicking Providers & Models in the Settings sidebar or Settings Search).
  useEffect(() => {
    if (!isProvidersRoute) return;
    if (!routeView && isOrbynHarnessEngine(routeProvider)) {
      setSelectedProviderId(null);
      setView((current) => (current.page === "list" ? current : { page: "list" }));
      navigate({ name: "settings", section: "providers", row: "harness-providers" });
      return;
    }
    if (routeView === "add-provider") {
      setSelectedProviderId(null);
      setView((current) => (current.page === "add-provider" ? current : { page: "add-provider" }));
    } else if (routeView === "registry") {
      setSelectedProviderId(null);
      setView((current) => (current.page === "registry" ? current : { page: "registry", returnTo: "list" }));
    } else {
      setView((current) => (current.page === "list" ? current : { page: "list" }));
      setSelectedProviderId(routeProvider ?? null);
    }
  }, [isProvidersRoute, routeView, routeProvider]);

  // Also return cleanly to Provider Index when clicking Providers & Models in sidebar while already on #/settings/providers.
  useEffect(() => {
    const onReset = (event: Event) => {
      if ((event as CustomEvent<string>).detail !== "providers") return;
      openerStack.current.length = 0;
      navDirection.current = "pop";
      setUpdatingAll(null);
      setSelectedProviderId(null);
      setView({ page: "list" });
    };
    window.addEventListener("orbyn:settings-section-reset", onReset);
    return () => window.removeEventListener("orbyn:settings-section-reset", onReset);
  }, []);

  const inSubView = updatingAll !== null || view.page !== "list" || selectedProviderId !== null;
  useEffect(() => {
    onSubViewChange?.(inSubView);
  }, [inSubView, onSubViewChange]);
  useEffect(() => () => { onSubViewChange?.(false); }, [onSubViewChange]);
  const [editing, setEditing] = useState<string | null>(null);
  const [creating, setCreating] = useState<{ instance: ProviderInstance; program: string; title: string } | null>(null);
  const { catalog, reload: reloadCatalog } = useProviderList(engines.data ?? []);
  const mounted = useRef(false);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; clearProviderDrafts(); }; }, []);
  const checkedAt = useRef<number | null>(null);
  if (engines.data && !offline) checkedAt.current = Date.now();

  useEffect(() => followEngineUpdates(), []);
  useEffect(() => {
    if (!updating) return;
    let active = true;
    let inFlight = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = () => {
      clearTimeout(timer);
      if (!active || document.hidden) return;
      timer = setTimeout(() => { void poll(); }, POLL_WHILE_UPDATING_MS);
    };
    const poll = async () => {
      if (!active || document.hidden || inFlight) return;
      inFlight = true;
      try {
        await refreshEngines();
      } finally {
        inFlight = false;
        schedule();
      }
    };
    const onVisibility = () => {
      if (document.hidden) {
        clearTimeout(timer);
        timer = undefined;
      } else {
        void poll();
      }
    };
    schedule();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      active = false;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [updating, refreshEngines]);

  // Escape leaves a provider sub-view back to the list (returning focus to its trigger) instead
  // of closing Settings. Dialogs, menus and text areas keep Escape for themselves.
  useEffect(() => {
    if (view.page === "list") return;
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.defaultPrevented || event.key !== "Escape") return;
      if (document.querySelector('dialog[open], [role="dialog"], .shell[data-drawer="open"]')) return;
      const target = event.target;
      if (target instanceof Element && target.closest('dialog[open], [role="dialog"], [role="menu"], [role="listbox"], [role="combobox"], [contenteditable="true"]')) return;
      if (target instanceof HTMLTextAreaElement) return;
      event.preventDefault();
      navDirection.current = "pop";
      const next: View = view.page === "registry" ? { page: view.returnTo } : { page: "list" };
      setView(next);
      syncProvidersHash(next.page === "list" ? {} : { providerView: next.page });
    };
    // Capture phase so this runs before the Settings page's own Escape-to-close listener.
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [view, syncProvidersHash]);

  // Move focus into a newly pushed view (search field or heading), and pop focus back to each
  // triggering control when navigating back through stacked sub-views.
  useEffect(() => {
    const root = viewRoot.current;
    if (!root) return;
    const visible = (element: HTMLElement) => !element.closest("[hidden]");
    if (navDirection.current === "pop") {
      const label = openerStack.current.pop() ?? "";
      if (!label) return;
      const trigger = [...root.querySelectorAll<HTMLElement>("button, a")].find((element) =>
        visible(element) && ((element.getAttribute("aria-label") ?? element.textContent ?? "").trim()) === label);
      trigger?.focus();
      return;
    }
    if (view.page === "list") return;
    const field = view.page === "add-provider"
      ? [...root.querySelectorAll<HTMLElement>('input[aria-label="Search providers"]')].find(visible) ?? null
      : null;
    const target = field
      ?? [...root.querySelectorAll<HTMLElement>(".set-back-title")].find(visible)
      ?? [...root.querySelectorAll<HTMLElement>("button")].find(visible);
    target?.focus();
  }, [view]);

  const recheck = async () => {
    setRefreshing(true);
    setError(null);
    try {
      await api.refreshEngines();
      await refreshEngines();
      if (mounted.current) await reloadCatalog();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setRefreshing(false);
    }
  };
  const resetToList = () => {
    navDirection.current = "pop";
    openerStack.current.length = 0;
    setSelectedProviderId(null);
    setView({ page: "list" });
    syncProvidersHash({});
  };
  const base = externalEngines.filter((engine) => !engine.instance_of);
  const editInstance = store.instances.find((entry) => entry.id === editing);
  const createModal = creating ? (
    <InstanceEditor
      store={store}
      engines={base}
      instance={creating.instance}
      create={{ program: creating.program, title: creating.title }}
      onClose={() => setCreating(null)}
      onSaved={() => { setCreating(null); resetToList(); }}
    />
  ) : null;

  if (updatingAll) return <div ref={viewRoot} className="providers-view" data-keep-route-focus><UpdateAllView engines={updatingAll} onBack={() => setUpdatingAll(null)} /></div>;
  if (view.page === "add-provider" || view.page === "registry") {
    const keepAddMounted = view.page === "add-provider" || view.returnTo === "add-provider";
    return (
      <div ref={viewRoot} className="providers-view" data-keep-route-focus>
        {keepAddMounted ? (
          <div hidden={view.page === "registry"}>
            <AddProviderView
              onBack={goBack}
              onOpen={openProviderFromAdd}
              onOpenRegistry={() => openView({ page: "registry", returnTo: "add-provider" })}
              onAddInstance={(choice) =>
                setCreating({
                  instance: { id: "", driver: choice.id, enabled: true },
                  program: choice.path ?? "",
                  title: `Add ${choice.name}`,
                })}
              onAddLocalAcp={() =>
                setCreating({
                  instance: { id: "", driver: "_local_acp", enabled: true },
                  program: "",
                  title: "Add a local ACP command",
                })}
            />
          </div>
        ) : null}
        {view.page === "registry" ? (
          <AcpRegistryView
            backLabel={view.returnTo === "add-provider" ? "Add provider" : "Providers"}
            onBack={goBack}
          />
        ) : null}
        {createModal}
      </div>
    );
  }

  return (
    <div ref={viewRoot} className="providers-view" data-keep-route-focus>
      <div className="section-bar">
        {updatable.length > 1 && !updating ? (
          <NativeButton size="sm" disabled={offline} onClick={() => setConfirmingAll(true)}>
            Update all
          </NativeButton>
        ) : null}
      </div>
      {confirmingAll ? (
        <ConfirmDialog
          title={`Update ${updatable.length} engines?`}
          confirmLabel={`Update ${updatable.length} engines`}
          onClose={() => setConfirmingAll(false)}
          onConfirm={async () => { setUpdatingAll(updatable); }}
        >
          <UpdateAllFacts engines={updatable} skipped={skippedNoInstaller(engines.data ?? [])} />
        </ConfirmDialog>
      ) : null}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
      {store.error || store.conflict ? (
        <p className="field-error" role="alert">{store.error ?? "Settings changed. Reload before saving."} <NativeButton size="sm" disabled={store.disabled && !store.conflict} onClick={store.reload}>Reload</NativeButton></p>
      ) : null}
      {offline ? (
        <SettingsBanner actions={<NativeButton size="sm" busy={refreshing} onClick={() => void recheck()}>Check again</NativeButton>}>
          You’re offline. Versions and sign-ins are from the last check{checkedAt.current !== null ? ` at ${new Date(checkedAt.current).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}` : ""}.
        </SettingsBanner>
      ) : null}
      {engines.error && !engines.data ? (
        <ErrorState title="Couldn't load providers" failure={engines.error} onRetry={() => void refreshEngines()} />
      ) : !engines.data ? (
        <Loading label="Loading providers" />
      ) : externalEngines.length === 0 && !store.instances.some((entry) => entry.driver === "_local_acp") ? (
        <div className="empty">
          <h4 className="empty-title">No providers yet</h4>
          <p>Add an agent installation to start threads.</p>
          <span className="set-tools">
            <NativeButton variant="primary" size="sm" onClick={() => openView({ page: "add-provider" })}>Add provider</NativeButton>
          </span>
        </div>
      ) : (
        <ProviderWorkspace
          engines={externalEngines}
          catalog={catalog}
          store={store}
          offline={offline}
          checking={refreshing}
          selectedProviderId={selectedProviderId}
          onProviderChange={handleProviderChange}
          onAddProvider={() => openView({ page: "add-provider" })}
          onRecheck={recheck}
          onReloadCatalog={async () => { await reloadCatalog(); }}
          onEditInstance={setEditing}
          onAddAccount={(driver) => {
            const chosen = base.find((engine) => engine.id === driver);
            setCreating({
              instance: { id: "", driver, enabled: true },
              program: "",
              title: `Add ${chosen?.name ?? driver} account`,
            });
          }}
          footer={(
            <AdvancedGroup id="providers-advanced" label="Advanced" summary="Provider updates and saved sign-ins">
              <PreferenceGroups groups={[{ title: "", rows: [
                { key: "enable_provider_update_checks", title: settingsLabel("providers-check-providers-for-updates"), description: "Look for newer versions of installed AI providers." },
                { key: "prefer_saved_login", title: settingsLabel("providers-prefer-saved-login"), description: "Use each provider’s saved sign-in. Ignore API keys and custom endpoints set through environment variables." },
              ] }]} />
            </AdvancedGroup>
          )}
        />
      )}
      {editInstance ? <InstanceEditor store={store} engines={base} instance={editInstance} onClose={() => setEditing(null)} /> : null}
      {createModal}
    </div>
  );
}
