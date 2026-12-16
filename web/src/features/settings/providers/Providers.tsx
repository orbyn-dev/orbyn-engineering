import { Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { EngineStatus } from "../../../api/types";
import type { ProviderInstance } from "../../../generated/ProviderInstance";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { ConfirmDialog } from "../../../ui/Dialog";
import { SettingRow } from "../rows/SettingRow";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { ErrorState, Loading } from "../../../product/ui/states";
import { InstanceEditor, useProviderInstances } from "./ProviderInstances";
import { ProviderDetail } from "./ProviderDetail";
import { AcpRegistryView } from "./AcpRegistry";
import { AddProviderView } from "./AddEngineView";
import { HistoryImportView } from "./ProviderViews";
import { ProviderListActions, ProviderTable, useProviderList } from "./ProviderTable";
import { SettingsBanner } from "../rows/SettingsBanner";
import { followEngineUpdates } from "./engineUpdates";
import { skippedNoInstaller, UpdateAllFacts, UpdateAllView } from "./UpdateAll";
import { hasProviderDetail, hasProviderDetailForDriver } from "./providerDetailFamily";
import { EngineHostGroup } from "../engineHost/HostGroup";
import { KeyStorageGroup } from "../engineHost/KeyStorage";
import { NeedsAttentionGroup } from "../engineHost/NeedsAttention";

const POLL_WHILE_UPDATING_MS = 1500;

/** An engine the service's update-all takes: owned, newer, not an instance, no signed warning. */
function wantsUpdate(engine: EngineStatus) {
  return !engine.instance_of && !!engine.update_command && !engine.compatibility
    && engine.latest !== null && engine.latest !== engine.version;
}

type View = { page: "list" } | { page: "detail"; id: string } | { page: "history" } | { page: "registry" } | { page: "add-provider" };

/** How many conversations Claude and Codex keep on this computer, as the service counts them. Hidden until it answers, and when there are none. */
function NativeSessionsRow({ engines, onReview }: { engines: EngineStatus[]; onReview(): void }) {
  const ids = ["claude", "codex"].filter((id) => engines.some((engine) => engine.id === id));
  const counts = useAsync(`native-session-counts:${ids.join()}`, async (signal) => {
    // One engine that cannot count must not hide the others.
    const settled = await Promise.allSettled(ids.map((id) => api.nativeSessionCount(id, signal)));
    if (signal.aborted) throw new DOMException("Aborted", "AbortError");
    return settled.flatMap((entry) => (entry.status === "fulfilled" ? [entry.value] : []));
  }, { keep: true });
  if (counts.status !== "ready") return null;
  const total = counts.data.reduce((sum, entry) => sum + entry.count, 0);
  if (total === 0) return null;
  return (
    <SettingRow title="Native sessions" description="Past conversations stored on this computer.">
      <NativeButton size="sm" onClick={onReview}>Review {total}{counts.data.some((entry) => entry.truncated) ? "+" : ""}</NativeButton>
    </SettingRow>
  );
}

export function ProvidersSection() {
  const engines = useWorkspace((state) => state.engines);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const store = useProviderInstances();
  const offline = useConnection((state) => state.offline);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const updating = engines.data?.some((engine) => engine.updating) ?? false;
  const updatable = (engines.data ?? []).filter(wantsUpdate);
  const [confirmingAll, setConfirmingAll] = useState(false);
  const [updatingAll, setUpdatingAll] = useState<EngineStatus[] | null>(null);
  const [view, setView] = useState<View>({ page: "list" });
  const [editing, setEditing] = useState<string | null>(null);
  const [creating, setCreating] = useState<{ instance: ProviderInstance; program: string; title: string } | null>(null);
  const { catalog, reload: reloadCatalog } = useProviderList(engines.data ?? []);
  const mounted = useRef(false);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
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
  const list = () => setView({ page: "list" });
  const base = (engines.data ?? []).filter((engine) => !engine.instance_of);
  const editInstance = store.instances.find((entry) => entry.id === editing);
  const createModal = creating ? (
    <InstanceEditor
      store={store}
      engines={base}
      instance={creating.instance}
      create={{ program: creating.program, title: creating.title }}
      onClose={() => setCreating(null)}
      onSaved={(saved) => setView(hasProviderDetailForDriver(saved.driver) ? { page: "detail", id: saved.id } : { page: "list" })}
    />
  ) : null;

  if (updatingAll) return <UpdateAllView engines={updatingAll} onBack={() => setUpdatingAll(null)} />;
  if (view.page === "history") return <HistoryImportView onBack={list} />;
  if (view.page === "registry") return <AcpRegistryView onBack={list} />;
  if (view.page === "add-provider") {
    return (
      <>
        <AddProviderView
          onBack={list}
          onOpen={(id) => setView({ page: "detail", id })}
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
        {createModal}
      </>
    );
  }
  const detail = view.page === "detail" ? engines.data?.find((engine) => engine.id === view.id) : undefined;
  if (detail && hasProviderDetail(detail)) {
    return (
      <>
        <ProviderDetail engine={detail} store={store} onBack={list} onEdit={() => setEditing(detail.id)} />
        {editInstance ? <InstanceEditor store={store} engines={base} instance={editInstance} onClose={() => setEditing(null)} /> : null}
      </>
    );
  }

  return (
    <>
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
      ) : engines.data.length === 0 ? (
        <div className="empty">
          <h4 className="empty-title">No providers yet</h4>
          <p>Add an agent installation to start threads.</p>
          <span className="set-tools">
            <NativeButton variant="primary" size="sm" onClick={() => setView({ page: "add-provider" })}>Add provider</NativeButton>
            <NativeButton size="sm" onClick={() => setView({ page: "registry" })}>ACP registry</NativeButton>
          </span>
        </div>
      ) : (<>
        <SettingsBanner role="note" tone="info" icon={<Info size={16} aria-hidden />}>
          Installed providers appear below. Badges show verified features; “Not verified” isn’t confirmed yet.
        </SettingsBanner>
        <NeedsAttentionGroup engines={base} onOpen={(id) => setView({ page: "detail", id })} />
        <ProviderTable engines={engines.data} catalog={catalog} store={store} onOpen={(id) => setView({ page: "detail", id })} onEdit={setEditing} />
        <ProviderListActions onAdd={() => setView({ page: "add-provider" })} onRecheck={() => void recheck()} checking={refreshing} />
        <AdvancedGroup id="providers-advanced" label="Advanced" summary="History import, ACP registry, engine host, and key storage">
          <SettingRow title="Agent history import" description="Import past local agent sessions without changing original files.">
            <NativeButton size="sm" onClick={() => setView({ page: "history" })}>Import…</NativeButton>
          </SettingRow>
          <NativeSessionsRow engines={engines.data} onReview={() => setView({ page: "history" })} />
          <SettingRow title="ACP registry" description="Install extra agents that support the Agent Client Protocol.">
            <NativeButton size="sm" onClick={() => setView({ page: "registry" })}>Browse</NativeButton>
          </SettingRow>
          <EngineHostGroup />
          <KeyStorageGroup />
        </AdvancedGroup>
      </>)}
      {editInstance ? <InstanceEditor store={store} engines={base} instance={editInstance} onClose={() => setEditing(null)} /> : null}
      {createModal}
    </>
  );
}
