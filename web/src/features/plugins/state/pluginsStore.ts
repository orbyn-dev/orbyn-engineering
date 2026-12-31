import { create } from "zustand";
import type {
  AppConsentGrant,
  ComputerHelperRestartResult,
  ComputerHistoryEntry,
  ComputerUseConfig,
  JsonValue,
  PluginDescriptor,
  PluginsOverview,
  RunningDesktopApp,
  UpsertAppConsentGrantRequest,
  VoiceConfig,
  VoiceStatus,
} from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { beginComputerConfigWrite, commitComputerConfig, isComputerConfigWriteCurrent, setComputerSafetyHelperOwned, subscribeComputerConfigSync } from "../../computer";
import { ApiFailure, api } from "../api";
import {
  openPermissionPane as openPermissionPaneBridge,
  readPermissionsGuideStatus,
  resetPermissionsBridge,
  startPermissionsPoll,
  stopPermissionsPoll,
  subscribePermissionsUpdates,
  type PermissionPane,
  type PermissionsGuideStatus,
} from "./permissionsBridge";
import {
  COMPUTER_USE_ID,
  SNAP_SHOT_ID,
  STREAMING_VOICE_ID,
  applyComputerOptimistic,
  applyVoiceOptimistic,
  clearSaving,
  reconcileOverview,
  sortGrants,
  updatePluginList,
} from "./pluginsStoreHelpers";
import { createSnapshotPrefSync } from "./snapshotPrefSync";

export const PLUGINS_UPDATED_EVENT = "orbyn:plugins-updated";

function notifyPluginsUpdated(): void {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(PLUGINS_UPDATED_EVENT));
  }
}

export interface PluginsState {
  overview: PluginsOverview | null;
  overviewStale: boolean;
  voiceConfig: VoiceConfig | null;
  computerConfig: ComputerUseConfig | null;
  grants: AppConsentGrant[];
  runningApps: RunningDesktopApp[];
  history: ComputerHistoryEntry[];
  voiceStatus: VoiceStatus | null;
  voiceStatusError: ApiFailure | null;
  permissions: PermissionsGuideStatus | null;
  helperRestartError: ApiFailure | null;
  loading: boolean;
  savingIds: Record<string, boolean>;
  error: ApiFailure | null;
  loadOverview(): Promise<PluginsOverview | null>;
  togglePlugin(id: string, enabled: boolean, config?: JsonValue): Promise<PluginDescriptor | null>;
  saveVoiceConfig(next: VoiceConfig): Promise<VoiceConfig | null>;
  saveComputerConfig(next: ComputerUseConfig): Promise<ComputerUseConfig | null>;
  loadComputerDetails(historyParams?: { thread_id?: string; limit?: number }): Promise<void>;
  loadRunningApps(): Promise<void>;
  upsertGrant(req: UpsertAppConsentGrantRequest): Promise<AppConsentGrant | null>;
  revokeGrant(appId: string): Promise<boolean>;
  /** Latest call resolves to the status or null on failure; a superseded call resolves undefined. */
  loadVoiceStatus(): Promise<VoiceStatus | null | undefined>;
  openPermissionPane(pane: PermissionPane): Promise<boolean>;
  refreshPermissions(): Promise<PermissionsGuideStatus | null>;
  restartHelper(): Promise<ComputerHelperRestartResult | null>;
  applyPermissionsUpdate(status: PermissionsGuideStatus): void;
  startPermissionPoll(panes?: PermissionPane[]): Promise<PermissionsGuideStatus | null>;
  stopPermissionPoll(): Promise<void>;
  reset(): void;
}

let overviewInflight: Promise<PluginsOverview | null> | null = null;
let stopPermissionsListener: (() => void) | null = null;
let resetSeq = 0;
let overviewSeq = 0;
let computerDetailsSeq = 0;
let runningAppsSeq = 0;
let grantsSeq = 0;
let voiceStatusSeq = 0;
let voiceSaveSeq = 0;
let computerSaveSeq = 0;
let pollSeq = 0;
let permissionsSeq = 0;
const toggleSeqById = new Map<string, number>();

function toBridgeFailure(failure: unknown): ApiFailure {
  if (failure instanceof ApiFailure) return failure;
  if (failure instanceof Error) {
    return new ApiFailure("desktop_bridge", failure.message.trim() || "Desktop bridge error.", 0);
  }
  if (typeof failure === "string" && failure.trim()) {
    return new ApiFailure("desktop_bridge", failure.trim(), 0);
  }
  return toFailure(failure);
}

function syncHelperSafety(status: PermissionsGuideStatus | null): void {
  if (status) setComputerSafetyHelperOwned(status.helper_installed === true);
}

function clearPollSubscription(): void {
  if (stopPermissionsListener) {
    stopPermissionsListener();
    stopPermissionsListener = null;
  }
}

/** Whether the store's own permissions poll listener is currently subscribed to live updates. */
export function hasActivePermissionPollListener(): boolean {
  return stopPermissionsListener !== null;
}

function applyCommittedComputer(state: PluginsState, saved: ComputerUseConfig): Partial<PluginsState> {
  return {
    savingIds: clearSaving(state.savingIds, COMPUTER_USE_ID),
    computerConfig: saved,
    overview: state.overview ? { ...state.overview, computer_use: saved, plugins: updatePluginList(state.overview.plugins, COMPUTER_USE_ID, { enabled: saved.enabled }) } : null,
  };
}

function applyScopedUpdate(
  state: PluginsState,
  id: string,
  patch: Partial<PluginDescriptor> | PluginDescriptor,
  computer: ComputerUseConfig | null,
  voice: VoiceConfig | null,
): Partial<PluginsState> {
  if (!state.overview) return {};
  const plugins = updatePluginList(state.overview.plugins, id, patch);
  if (id === COMPUTER_USE_ID && computer) {
    return { computerConfig: computer, overview: { ...state.overview, computer_use: computer, plugins } };
  }
  if (id === STREAMING_VOICE_ID && voice) {
    return { voiceConfig: voice, overview: { ...state.overview, voice, plugins } };
  }
  return { overview: { ...state.overview, plugins } };
}

function initialPluginsState() {
  return {
    overview: null as PluginsOverview | null,
    overviewStale: false,
    voiceConfig: null as VoiceConfig | null,
    computerConfig: null as ComputerUseConfig | null,
    grants: [] as AppConsentGrant[],
    runningApps: [] as RunningDesktopApp[],
    history: [] as ComputerHistoryEntry[],
    voiceStatus: null as VoiceStatus | null,
    voiceStatusError: null as ApiFailure | null,
    permissions: null as PermissionsGuideStatus | null,
    helperRestartError: null as ApiFailure | null,
    loading: false,
    savingIds: {} as Record<string, boolean>,
    error: null as ApiFailure | null,
  };
}

export const usePluginsStore = create<PluginsState>((set, get) => ({
  ...initialPluginsState(),

  loadOverview() {
    if (overviewInflight) return overviewInflight;
    const rSeq = resetSeq;
    const seq = ++overviewSeq;
    set({ loading: true, error: null });
    overviewInflight = api
      .pluginsOverview()
      .then(
        (fetched) => {
          if (rSeq !== resetSeq) return null;
          const current = get();
          if (seq !== overviewSeq) {
            if (current.overview !== null) {
              set({ loading: false, overviewStale: false });
              return current.overview;
            }
            const merged = reconcileOverview(fetched, current.voiceConfig, current.computerConfig);
            set({ overview: merged, voiceConfig: merged.voice, computerConfig: merged.computer_use, loading: false, overviewStale: false });
            snapshotPrefSync.onOverviewLoaded(merged);
            return merged;
          }
          set({ overview: fetched, voiceConfig: fetched.voice, computerConfig: fetched.computer_use, error: null, loading: false, overviewStale: false });
          snapshotPrefSync.onOverviewLoaded(fetched);
          return fetched;
        },
        (failure: unknown) => {
          if (rSeq !== resetSeq) return null;
          set((state) => ({
            error: seq === overviewSeq ? toFailure(failure) : state.error,
            overviewStale: seq === overviewSeq ? state.overview !== null : state.overviewStale,
            loading: false,
          }));
          return null;
        },
      )
      .finally(() => {
        if (rSeq === resetSeq) overviewInflight = null;
      });
    return overviewInflight;
  },

  async togglePlugin(id, enabled, config) {
    const rSeq = resetSeq;
    overviewSeq += 1;
    const toggleSeq = (toggleSeqById.get(id) ?? 0) + 1;
    toggleSeqById.set(id, toggleSeq);
    const isComputerToggle = id === COMPUTER_USE_ID;
    const computerWriteGen = isComputerToggle ? beginComputerConfigWrite() : 0;

    const prevOverview = get().overview;
    const prevDescriptor = prevOverview?.plugins.find((plugin) => plugin.id === id) ?? null;
    const prevComputer = get().computerConfig ?? prevOverview?.computer_use ?? null;
    const prevVoice = get().voiceConfig ?? prevOverview?.voice ?? null;

    set((state) => {
      const savingIds = { ...state.savingIds, [id]: true };
      if (!state.overview) return { savingIds, error: null };
      const nextComputer = isComputerToggle ? applyComputerOptimistic(state.overview.computer_use, enabled, config) : null;
      const nextVoice = id === STREAMING_VOICE_ID ? applyVoiceOptimistic(state.overview.voice, enabled, config) : null;
      const nextEnabled = nextComputer?.enabled ?? nextVoice?.enabled ?? enabled;
      return { savingIds, error: null, ...applyScopedUpdate(state, id, { enabled: nextEnabled }, nextComputer, nextVoice) };
    });
    if (id === SNAP_SHOT_ID) snapshotPrefSync.onToggleStarted(enabled);

    try {
      const updated = await api.togglePlugin(id, config !== undefined ? { enabled, config } : { enabled });
      if (rSeq !== resetSeq || toggleSeq !== toggleSeqById.get(id) || (isComputerToggle && !isComputerConfigWriteCurrent(computerWriteGen))) return updated;
      overviewSeq += 1;
      let committed: ComputerUseConfig | null = null;
      set((state) => {
        const savingIds = clearSaving(state.savingIds, id);
        if (!state.overview) return { savingIds };
        const nextComputer = isComputerToggle ? applyComputerOptimistic(state.overview.computer_use, updated.enabled, config) : null;
        if (nextComputer) committed = nextComputer;
        const nextVoice = id === STREAMING_VOICE_ID ? applyVoiceOptimistic(state.overview.voice, updated.enabled, config) : null;
        return { savingIds, ...applyScopedUpdate(state, id, updated, nextComputer, nextVoice) };
      });
      if (committed) commitComputerConfig(committed, computerWriteGen, "plugins");
      if (id === SNAP_SHOT_ID) snapshotPrefSync.onToggleSettled(get().overview, updated.enabled);
      if (id === COMPUTER_USE_ID || id === STREAMING_VOICE_ID || id === SNAP_SHOT_ID) {
        notifyPluginsUpdated();
      }
      return updated;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || toggleSeq !== toggleSeqById.get(id) || (isComputerToggle && !isComputerConfigWriteCurrent(computerWriteGen))) return null;
      const rollbackEnabled = prevDescriptor?.enabled ?? !enabled;
      set((state) => {
        const savingIds = clearSaving(state.savingIds, id);
        if (!state.overview || !prevOverview) return { savingIds, error: toFailure(failure) };
        const patch = prevDescriptor ?? { enabled: state.overview.plugins.find((p) => p.id === id)?.enabled ?? enabled };
        return {
          savingIds,
          error: toFailure(failure),
          ...applyScopedUpdate(
            state,
            id,
            patch,
            prevComputer ?? prevOverview.computer_use,
            prevVoice ?? prevOverview.voice,
          ),
        };
      });
      if (id === SNAP_SHOT_ID) snapshotPrefSync.onToggleSettled(get().overview, rollbackEnabled);
      return null;
    }
  },

  async saveVoiceConfig(next) {
    const rSeq = resetSeq;
    const saveSeq = ++voiceSaveSeq;
    overviewSeq += 1;
    set((state) => ({ savingIds: { ...state.savingIds, [STREAMING_VOICE_ID]: true }, error: null }));
    try {
      const saved = await api.updateVoiceConfig(next);
      if (rSeq !== resetSeq || saveSeq !== voiceSaveSeq) return saved;
      overviewSeq += 1;
      set((state) => ({
        savingIds: clearSaving(state.savingIds, STREAMING_VOICE_ID),
        voiceConfig: saved,
        overview: state.overview
          ? { ...state.overview, voice: saved, plugins: updatePluginList(state.overview.plugins, STREAMING_VOICE_ID, { enabled: saved.enabled }) }
          : null,
        voiceStatus: null,
      }));
      await get().loadVoiceStatus();
      notifyPluginsUpdated();
      return saved;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || saveSeq !== voiceSaveSeq) return null;
      set((state) => ({ savingIds: clearSaving(state.savingIds, STREAMING_VOICE_ID), error: toFailure(failure) }));
      return null;
    }
  },

  async saveComputerConfig(next) {
    const rSeq = resetSeq;
    const saveSeq = ++computerSaveSeq;
    const writeGen = beginComputerConfigWrite();
    overviewSeq += 1;
    set((state) => ({ savingIds: { ...state.savingIds, [COMPUTER_USE_ID]: true }, error: null }));
    try {
      const saved = await api.updateComputerConfig(next);
      if (rSeq !== resetSeq || saveSeq !== computerSaveSeq || !isComputerConfigWriteCurrent(writeGen)) return saved;
      overviewSeq += 1;
      set((state) => applyCommittedComputer(state, saved));
      commitComputerConfig(saved, writeGen, "plugins");
      notifyPluginsUpdated();
      return saved;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || saveSeq !== computerSaveSeq || !isComputerConfigWriteCurrent(writeGen)) return null;
      set((state) => ({ savingIds: clearSaving(state.savingIds, COMPUTER_USE_ID), error: toFailure(failure) }));
      return null;
    }
  },

  async loadComputerDetails(historyParams) {
    const rSeq = resetSeq;
    const seq = ++computerDetailsSeq;
    const gSeq = grantsSeq;
    const pSeq = permissionsSeq;
    void get().loadRunningApps();
    try {
      const [grants, history, permissions] = await Promise.all([
        api.listComputerGrants(),
        api.listComputerHistory(historyParams),
        readPermissionsGuideStatus().catch((failure: unknown) => {
          // A newer poll owns permissions, but the grants and history are still current.
          if (pSeq !== permissionsSeq) return null;
          throw failure;
        }),
      ]);
      if (rSeq !== resetSeq || seq !== computerDetailsSeq) return;
      const applyPermissions = permissions !== null && pSeq === permissionsSeq;
      if (applyPermissions) syncHelperSafety(permissions);
      set(() => ({
        ...(gSeq === grantsSeq ? { grants: sortGrants(grants) } : {}),
        ...(applyPermissions ? { permissions } : {}),
        history,
      }));
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || seq !== computerDetailsSeq) return;
      set({ error: toBridgeFailure(failure) });
    }
  },

  async loadRunningApps() {
    const rSeq = resetSeq;
    const raSeq = ++runningAppsSeq;
    try {
      const runningApps = await api.listComputerApps();
      if (rSeq !== resetSeq || raSeq !== runningAppsSeq) return;
      set({ runningApps });
    } catch {
      // Non-fatal on unsupported platforms or when desktop driver is unavailable.
    }
  },

  async upsertGrant(req) {
    const rSeq = resetSeq;
    grantsSeq += 1;
    set((state) => ({ savingIds: { ...state.savingIds, computer_grants: true }, error: null }));
    try {
      const saved = await api.upsertComputerGrant(req);
      if (rSeq !== resetSeq) return saved;
      grantsSeq += 1;
      set((state) => ({
        savingIds: clearSaving(state.savingIds, "computer_grants"),
        grants: sortGrants([...state.grants.filter((grant) => grant.app_id !== saved.app_id), saved]),
      }));
      return saved;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq) return null;
      set((state) => ({ savingIds: clearSaving(state.savingIds, "computer_grants"), error: toFailure(failure) }));
      return null;
    }
  },

  async revokeGrant(appId) {
    const rSeq = resetSeq;
    grantsSeq += 1;
    const key = `grant:${appId}`;
    set((state) => ({ savingIds: { ...state.savingIds, [key]: true }, error: null }));
    try {
      const result = await api.deleteComputerGrant(appId);
      if (rSeq !== resetSeq) return result.deleted;
      grantsSeq += 1;
      set((state) => ({
        savingIds: clearSaving(state.savingIds, key),
        grants: result.deleted ? state.grants.filter((grant) => grant.app_id !== appId) : state.grants,
      }));
      return result.deleted;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq) return false;
      set((state) => ({ savingIds: clearSaving(state.savingIds, key), error: toFailure(failure) }));
      return false;
    }
  },

  async loadVoiceStatus() {
    const rSeq = resetSeq;
    const seq = ++voiceStatusSeq;
    set({ voiceStatusError: null });
    try {
      const voiceStatus = await api.voiceStatus();
      // A newer check owns the status; a superseded one never reports a failure or overwrites it.
      if (rSeq !== resetSeq || seq !== voiceStatusSeq) return undefined;
      set({ voiceStatus, voiceStatusError: null });
      return voiceStatus;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || seq !== voiceStatusSeq) return undefined;
      set({ voiceStatusError: toFailure(failure) });
      return null;
    }
  },

  async openPermissionPane(pane) {
    const rSeq = resetSeq;
    const seq = pollSeq;
    try {
      const opened = await openPermissionPaneBridge(pane);
      if (rSeq !== resetSeq || seq !== pollSeq) return false;
      if (opened) {
        await get().startPermissionPoll([pane]);
      }
      return opened;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || seq !== pollSeq) return false;
      set({ error: toBridgeFailure(failure) });
      return false;
    }
  },

  async refreshPermissions() {
    const rSeq = resetSeq;
    const seq = ++permissionsSeq;
    try {
      const status = await readPermissionsGuideStatus();
      if (rSeq !== resetSeq || seq !== permissionsSeq) return null;
      const helperRequiredGranted =
        status.helper_installed === true && status.accessibility && status.screen_recording;
      const done = status.all_granted || helperRequiredGranted;
      const nextStatus = done && status.polling ? { ...status, polling: false } : status;
      syncHelperSafety(nextStatus);
      set({ permissions: nextStatus });
      if (done && status.polling) {
        clearPollSubscription();
        void stopPermissionsPoll().catch(() => undefined);
      } else if (!nextStatus.polling || done) {
        clearPollSubscription();
      }
      return nextStatus;
    } catch {
      return null;
    }
  },

  async restartHelper() {
    const rSeq = resetSeq;
    set((state) => ({
      savingIds: { ...state.savingIds, computer_helper: true },
      helperRestartError: null,
    }));
    try {
      const result = await api.restartComputerHelper();
      if (rSeq !== resetSeq) return null;
      await get().refreshPermissions();
      if (rSeq !== resetSeq) return null;
      const errText = result.error?.trim() || null;
      set((state) => ({
        savingIds: clearSaving(state.savingIds, "computer_helper"),
        helperRestartError: errText ? new ApiFailure("helper_restart", errText, 0) : null,
      }));
      return result;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq) return null;
      await get().refreshPermissions();
      if (rSeq !== resetSeq) return null;
      set((state) => ({
        savingIds: clearSaving(state.savingIds, "computer_helper"),
        helperRestartError: toFailure(failure),
      }));
      return null;
    }
  },

  applyPermissionsUpdate(status) {
    permissionsSeq += 1;
    syncHelperSafety(status);
    set({ permissions: status });
  },

  async startPermissionPoll(panes) {
    const rSeq = resetSeq;
    const seq = ++pollSeq;
    permissionsSeq += 1;
    clearPollSubscription();
    const localUnlisten = subscribePermissionsUpdates((status) => {
      if (rSeq !== resetSeq || seq !== pollSeq) return;
      permissionsSeq += 1;
      syncHelperSafety(status);
      set({ permissions: status });
      if (!status.polling || status.all_granted) clearPollSubscription();
    });
    stopPermissionsListener = localUnlisten;
    try {
      const status = await startPermissionsPoll(panes);
      if (rSeq !== resetSeq || seq !== pollSeq) {
        localUnlisten();
        if (stopPermissionsListener === localUnlisten) stopPermissionsListener = null;
        return get().permissions;
      }
      permissionsSeq += 1;
      syncHelperSafety(status);
      set({ permissions: status });
      if (!status.polling || status.all_granted) clearPollSubscription();
      return status;
    } catch (failure: unknown) {
      localUnlisten();
      if (stopPermissionsListener === localUnlisten) stopPermissionsListener = null;
      if (rSeq !== resetSeq || seq !== pollSeq) return null;
      set({ error: toBridgeFailure(failure) });
      return null;
    }
  },

  async stopPermissionPoll() {
    const rSeq = resetSeq;
    const seq = ++pollSeq;
    permissionsSeq += 1;
    clearPollSubscription();
    try {
      const status = await stopPermissionsPoll();
      if (rSeq !== resetSeq || seq !== pollSeq) return;
      permissionsSeq += 1;
      set((state) => ({
        permissions: status ?? (state.permissions ? { ...state.permissions, polling: false } : null),
      }));
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || seq !== pollSeq) return;
      set({ error: toBridgeFailure(failure) });
    }
  },

  reset() {
    resetSeq += 1;
    overviewSeq += 1;
    computerDetailsSeq += 1;
    runningAppsSeq += 1;
    grantsSeq += 1;
    voiceStatusSeq += 1;
    voiceSaveSeq += 1;
    computerSaveSeq += 1;
    pollSeq += 1;
    permissionsSeq += 1;
    toggleSeqById.clear();
    overviewInflight = null;
    snapshotPrefSync.reset();
    clearPollSubscription();
    resetPermissionsBridge();
    set(initialPluginsState());
  },
}));

const snapshotPrefSync = createSnapshotPrefSync(() => usePluginsStore.getState());

subscribeComputerConfigSync((event) => {
  if (event.kind === "stop_started") {
    computerSaveSeq += 1;
    overviewSeq += 1;
    toggleSeqById.set(COMPUTER_USE_ID, (toggleSeqById.get(COMPUTER_USE_ID) ?? 0) + 1);
    usePluginsStore.setState((state) => (state.savingIds[COMPUTER_USE_ID] ? { savingIds: clearSaving(state.savingIds, COMPUTER_USE_ID) } : state));
  } else if (event.kind === "config_committed" && event.source === "control") {
    computerSaveSeq += 1;
    overviewSeq += 1;
    usePluginsStore.setState((state) => applyCommittedComputer(state, event.config));
  }
});

/** Resets all plugins store state and inflight requests (intended for tests). */
export function resetPluginsStore(): void {
  usePluginsStore.getState().reset();
}
