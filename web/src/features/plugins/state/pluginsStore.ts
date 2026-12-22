import { create } from "zustand";
import type {
  AppConsentGrant,
  ComputerHistoryEntry,
  ComputerMode,
  ComputerUseConfig,
  JsonValue,
  PluginDescriptor,
  PluginsOverview,
  RunningDesktopApp,
  UpsertAppConsentGrantRequest,
  VoiceConfig,
  VoiceEngineKind,
  VoiceStatus,
} from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { ApiFailure, api } from "../api";
import {
  openPermissionPane as openPermissionPaneBridge,
  readPermissionsGuideStatus,
  startPermissionsPoll,
  stopPermissionsPoll,
  subscribePermissionsUpdates,
  type PermissionPane,
  type PermissionsGuideStatus,
} from "./permissionsBridge";

const COMPUTER_USE_ID = "computer_use";
const STREAMING_VOICE_ID = "streaming_voice";
export const PLUGINS_UPDATED_EVENT = "orbyn:plugins-updated";

function notifyPluginsUpdated(): void {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(PLUGINS_UPDATED_EVENT));
  }
}

export interface PluginsState {
  overview: PluginsOverview | null;
  voiceConfig: VoiceConfig | null;
  computerConfig: ComputerUseConfig | null;
  grants: AppConsentGrant[];
  runningApps: RunningDesktopApp[];
  history: ComputerHistoryEntry[];
  voiceStatus: VoiceStatus | null;
  voiceStatusError: ApiFailure | null;
  permissions: PermissionsGuideStatus | null;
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

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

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

function normalizeComputerConfig(next: ComputerUseConfig): ComputerUseConfig {
  if (!next.enabled) return { ...next, mode: "off" };
  return next.mode === "off" ? { ...next, mode: "guide_only" } : next;
}

function applyComputerOptimistic(current: ComputerUseConfig, enabled: boolean, config?: JsonValue): ComputerUseConfig {
  const next: ComputerUseConfig = { ...current, enabled };
  if (isRecord(config)) {
    if (config.mode === "off" || config.mode === "guide_only" || config.mode === "controlled") next.mode = config.mode as ComputerMode;
    if (typeof config.pointer_pause === "boolean") next.pointer_pause = config.pointer_pause;
    if (typeof config.double_esc_abort === "boolean") next.double_esc_abort = config.double_esc_abort;
  }
  return normalizeComputerConfig(next);
}

function applyVoiceOptimistic(current: VoiceConfig, enabled: boolean, config?: JsonValue): VoiceConfig {
  const next: VoiceConfig = { ...current, enabled };
  if (isRecord(config)) {
    if (config.engine === "builtin_sherpa" || config.engine === "os_native") next.engine = config.engine as VoiceEngineKind;
    if (typeof config.hotkey === "string" && config.hotkey.trim()) next.hotkey = config.hotkey.trim();
    if (typeof config.floating_pill === "boolean") next.floating_pill = config.floating_pill;
    if (typeof config.tts_replies === "boolean") next.tts_replies = config.tts_replies;
    if (typeof config.include_active_window_default === "boolean") {
      next.include_active_window_default = config.include_active_window_default;
    }
    if (
      config.mode === "dictation" ||
      config.mode === "push_to_talk" ||
      config.mode === "continuous"
    ) {
      next.mode = config.mode;
    }
    if (
      config.live_provider === "local_hybrid" ||
      config.live_provider === "gemini_live" ||
      config.live_provider === "openai_realtime"
    ) {
      next.live_provider = config.live_provider;
    }
  }
  return next;
}

function sortGrants(grants: AppConsentGrant[]): AppConsentGrant[] {
  return [...grants].sort(
    (a, b) => a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" }) || a.app_id.localeCompare(b.app_id),
  );
}

function updatePluginList(
  plugins: PluginDescriptor[],
  id: string,
  patch: Partial<PluginDescriptor> | PluginDescriptor,
): PluginDescriptor[] {
  return plugins.map((plugin) => (plugin.id === id ? { ...plugin, ...patch } : plugin));
}

function clearSaving(savingIds: Record<string, boolean>, key: string): Record<string, boolean> {
  const next = { ...savingIds };
  delete next[key];
  return next;
}

function clearPollSubscription(): void {
  if (stopPermissionsListener) {
    stopPermissionsListener();
    stopPermissionsListener = null;
  }
}

function reconcileOverview(
  fetched: PluginsOverview,
  voiceOverride: VoiceConfig | null,
  computerOverride: ComputerUseConfig | null,
): PluginsOverview {
  const voice = voiceOverride ?? fetched.voice;
  const computer_use = computerOverride ?? fetched.computer_use;
  let plugins = fetched.plugins;
  if (voiceOverride) plugins = updatePluginList(plugins, STREAMING_VOICE_ID, { enabled: voiceOverride.enabled });
  if (computerOverride) plugins = updatePluginList(plugins, COMPUTER_USE_ID, { enabled: computerOverride.enabled });
  return { plugins, computer_use, voice };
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

export const usePluginsStore = create<PluginsState>((set, get) => ({
  overview: null,
  voiceConfig: null,
  computerConfig: null,
  grants: [],
  runningApps: [],
  history: [],
  voiceStatus: null,
  voiceStatusError: null,
  permissions: null,
  loading: false,
  savingIds: {},
  error: null,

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
              set({ loading: false });
              return current.overview;
            }
            const merged = reconcileOverview(fetched, current.voiceConfig, current.computerConfig);
            set({ overview: merged, voiceConfig: merged.voice, computerConfig: merged.computer_use, loading: false });
            return merged;
          }
          set({ overview: fetched, voiceConfig: fetched.voice, computerConfig: fetched.computer_use, error: null, loading: false });
          return fetched;
        },
        (failure: unknown) => {
          if (rSeq !== resetSeq) return null;
          set((state) => ({ error: seq === overviewSeq ? toFailure(failure) : state.error, loading: false }));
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

    const prevOverview = get().overview;
    const prevDescriptor = prevOverview?.plugins.find((plugin) => plugin.id === id) ?? null;
    const prevComputer = get().computerConfig ?? prevOverview?.computer_use ?? null;
    const prevVoice = get().voiceConfig ?? prevOverview?.voice ?? null;

    set((state) => {
      const savingIds = { ...state.savingIds, [id]: true };
      if (!state.overview) return { savingIds, error: null };
      const nextComputer = id === COMPUTER_USE_ID ? applyComputerOptimistic(state.overview.computer_use, enabled, config) : null;
      const nextVoice = id === STREAMING_VOICE_ID ? applyVoiceOptimistic(state.overview.voice, enabled, config) : null;
      const nextEnabled = nextComputer?.enabled ?? nextVoice?.enabled ?? enabled;
      return { savingIds, error: null, ...applyScopedUpdate(state, id, { enabled: nextEnabled }, nextComputer, nextVoice) };
    });

    try {
      const updated = await api.togglePlugin(id, config !== undefined ? { enabled, config } : { enabled });
      if (rSeq !== resetSeq || toggleSeq !== toggleSeqById.get(id)) return updated;
      overviewSeq += 1;
      set((state) => {
        const savingIds = clearSaving(state.savingIds, id);
        if (!state.overview) return { savingIds };
        const nextComputer = id === COMPUTER_USE_ID ? applyComputerOptimistic(state.overview.computer_use, updated.enabled, config) : null;
        const nextVoice = id === STREAMING_VOICE_ID ? applyVoiceOptimistic(state.overview.voice, updated.enabled, config) : null;
        return { savingIds, ...applyScopedUpdate(state, id, updated, nextComputer, nextVoice) };
      });
      if (id === COMPUTER_USE_ID || id === STREAMING_VOICE_ID) {
        notifyPluginsUpdated();
      }
      return updated;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || toggleSeq !== toggleSeqById.get(id)) return null;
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
    overviewSeq += 1;
    set((state) => ({ savingIds: { ...state.savingIds, [COMPUTER_USE_ID]: true }, error: null }));
    try {
      const saved = await api.updateComputerConfig(next);
      if (rSeq !== resetSeq || saveSeq !== computerSaveSeq) return saved;
      overviewSeq += 1;
      set((state) => ({
        savingIds: clearSaving(state.savingIds, COMPUTER_USE_ID),
        computerConfig: saved,
        overview: state.overview
          ? { ...state.overview, computer_use: saved, plugins: updatePluginList(state.overview.plugins, COMPUTER_USE_ID, { enabled: saved.enabled }) }
          : null,
      }));
      notifyPluginsUpdated();
      return saved;
    } catch (failure: unknown) {
      if (rSeq !== resetSeq || saveSeq !== computerSaveSeq) return null;
      set((state) => ({ savingIds: clearSaving(state.savingIds, COMPUTER_USE_ID), error: toFailure(failure) }));
      return null;
    }
  },

  async loadComputerDetails(historyParams) {
    const rSeq = resetSeq;
    const seq = ++computerDetailsSeq;
    const raSeq = ++runningAppsSeq;
    const gSeq = grantsSeq;
    try {
      const [grants, history, permissions, runningApps] = await Promise.all([
        api.listComputerGrants(),
        api.listComputerHistory(historyParams),
        readPermissionsGuideStatus(),
        api.listComputerApps().catch(() => [] as RunningDesktopApp[]),
      ]);
      if (rSeq !== resetSeq || seq !== computerDetailsSeq) return;
      set((state) => ({
        ...(gSeq === grantsSeq ? { grants: sortGrants(grants) } : {}),
        ...(raSeq === runningAppsSeq ? { runningApps } : {}),
        history,
        permissions: state.permissions?.polling ? state.permissions : permissions,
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
      let applied: PermissionsGuideStatus | null = null;
      set((state) => {
        if (state.permissions?.polling) {
          applied = state.permissions;
          return {};
        }
        applied = status;
        return { permissions: status };
      });
      return applied;
    } catch {
      return null;
    }
  },

  applyPermissionsUpdate(status) {
    permissionsSeq += 1;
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
    clearPollSubscription();
    set({
      overview: null,
      voiceConfig: null,
      computerConfig: null,
      grants: [],
      runningApps: [],
      history: [],
      voiceStatus: null,
      voiceStatusError: null,
      permissions: null,
      loading: false,
      savingIds: {},
      error: null,
    });
  },
}));

/** Resets all plugins store state and inflight requests (intended for tests). */
export function resetPluginsStore(): void {
  usePluginsStore.getState().reset();
}
