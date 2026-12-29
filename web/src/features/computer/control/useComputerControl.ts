import { useEffect } from "react";
import { create } from "zustand";
import { listenBridgeEvent } from "../../../api/bridge";
import { api } from "../../../api/client";
import type { ComputerMode, ComputerUseConfig } from "../../../api/types";
import { isRecord } from "../../../lib/storage";
import { beginComputerConfigWrite, beginComputerStop, commitComputerConfig, getComputerConfigGen, isComputerConfigWriteCurrent, resetComputerConfigSync, subscribeComputerConfigSync } from "./computerConfigSync";
import {
  computerOverlayClear,
  computerSafetyConfigure,
  computerSafetyPanicStop,
  computerSafetyStart,
  computerSafetyStop,
  hasComputerSafetyBridge,
  installDoubleEscListener,
  isComputerSafetyHelperOwned,
  captureHelperOwnershipProbe,
  invalidateHelperOwnershipProbe,
  subscribeComputerSafetyHelperOwned,
} from "./computerSafety";
import {
  COMPUTER_PREVIEW_THUMBNAIL_EVENT,
  COMPUTER_TCC_UPDATED_EVENT,
  parseTccStatus,
  readOptionalString,
  safePreviewDataUrl as safeThumbnailUrl,
  type TccCompanionStatus,
} from "./computerTccBridge";
import {
  CLEARED_PREVIEW_STATE,
  reducePreviewThumbnail,
  type PreviewStateSlice,
} from "./useComputerPreview";
import { toFailure } from "../../../lib/useAsync";
import {
  OVERLAY_COMMAND_EVENT,
  OVERLAY_MODE_EVENT,
  parseOverlayCommandEvent,
  parseOverlayModePayload,
} from "../overlay";

export const COMPUTER_PAUSED_EVENT = "computer:paused_by_human";
export const COMPUTER_INTERRUPTED_EVENT = "computer:interrupted";
export const COMPUTER_ABORTED_EVENT = "computer:aborted";

export const COMPUTER_CONTROL_EVENTS = {
  overlayMode: OVERLAY_MODE_EVENT,
  overlayCommand: OVERLAY_COMMAND_EVENT,
  pausedByHuman: COMPUTER_PAUSED_EVENT,
  interrupted: COMPUTER_INTERRUPTED_EVENT,
  aborted: COMPUTER_ABORTED_EVENT,
  previewThumbnail: COMPUTER_PREVIEW_THUMBNAIL_EVENT,
  tccUpdated: COMPUTER_TCC_UPDATED_EVENT,
} as const;

const DEFAULT_CONFIG: ComputerUseConfig = {
  enabled: false,
  mode: "off",
  pointer_pause: true,
  double_esc_abort: true,
};

const DEFAULT_PAUSE_REASON = "Pointer movement or key input paused agent control";

export interface ComputerControlState extends PreviewStateSlice {
  visible: boolean;
  operating: boolean;
  activeAppName: string | null;
  activeAppId: string | null;
  mode: ComputerMode;
  config: ComputerUseConfig;
  pausedByHuman: boolean;
  resumeMode: ComputerMode;
  pauseReason: string | null;
  tccStatus: TccCompanionStatus | null;
  busy: boolean;
  stopping: boolean;
  error: string | null;
  syncConfig(config: ComputerUseConfig): void;
  setActiveApp(app: { appId?: string | null; appName?: string | null; previewThumbnailUrl?: string | null }): void;
  applyOverlayMode(mode: ComputerMode): void;
  applyOverlayCommand(payload: unknown): void;
  applyPreviewThumbnail(payload: unknown): void;
  applyTccStatus(payload: unknown): void;
  clearTccError(): void;
  handleInterrupted(): void;
  pause(reason?: string): Promise<void>;
  resume(): Promise<void>;
  stopPanic(fromShell?: boolean): Promise<void>;
  reset(): void;
}

function computeVisible(
  pausedByHuman: boolean,
  activeAppName: string | null,
  operating: boolean,
  error: string | null,
): boolean {
  return pausedByHuman || operating || activeAppName !== null || error !== null;
}

let safetyArmed = false;
let safetyArmGen = 0;

function startSafety(config: ComputerUseConfig): Promise<unknown> {
  safetyArmGen += 1;
  safetyArmed = true;
  return computerSafetyStart(
    { pointerPause: config.pointer_pause, doubleEscAbort: config.double_esc_abort },
    { throwOnError: true },
  );
}

function armSafetyIfControlled(config: ComputerUseConfig): void {
  if (!config.enabled || config.mode !== "controlled" || safetyArmed || isComputerSafetyHelperOwned()) return;
  const pending = startSafety(config);
  const gen = safetyArmGen;
  void pending.catch(() => {
    if (safetyArmGen === gen) safetyArmed = false;
  });
}

function disarmSafetyIfArmed(): void {
  if (!safetyArmed) return;
  safetyArmGen += 1;
  safetyArmed = false;
  void computerSafetyStop();
}

function syncOperationSafety({ operating, pausedByHuman, config }: ComputerControlState): void {
  if (!operating) disarmSafetyIfArmed();
  else if (!pausedByHuman) armSafetyIfControlled(config);
}

subscribeComputerSafetyHelperOwned((owned) => {
  if (owned) disarmSafetyIfArmed();
  else syncOperationSafety(useComputerControlStore.getState());
});

async function disableControl(config: ComputerUseConfig): Promise<ComputerUseConfig> {
  const saved = await api.updateComputerConfig({ ...config, enabled: false, mode: "off" });
  if (saved.enabled || saved.mode !== "off") throw new Error("Computer control is still enabled.");
  return saved;
}

// Bumped by local state changes and again when a control write settles, so a config GET
// started during a pause/resume/stop cannot apply its stale reply over the settled state.
let mutationSeq = 0;
// A physical takeover can arrive while the resume request is in flight.
// Serialize disabling writes behind it, with an abort taking precedence.
let pendingTakeover: { stop: boolean; reason?: string } | null = null;

async function finishControlChange(stopping = false): Promise<void> {
  const next = pendingTakeover;
  pendingTakeover = null;
  useComputerControlStore.setState({ busy: false });
  if (stopping && !useComputerControlStore.getState().error) return;
  if (next?.stop) await useComputerControlStore.getState().stopPanic(true);
  else if (next) await useComputerControlStore.getState().pause(next.reason);
}

export const useComputerControlStore = create<ComputerControlState>((set, get) => ({
  visible: false,
  operating: false,
  activeAppName: null,
  activeAppId: null,
  mode: "off",
  config: { ...DEFAULT_CONFIG },
  pausedByHuman: false,
  resumeMode: "off",
  pauseReason: null,
  ...CLEARED_PREVIEW_STATE,
  tccStatus: null,
  busy: false,
  stopping: false,
  error: null,

  syncConfig(config) {
    mutationSeq += 1;
    const prev = get();
    const wasControlled = prev.config.enabled && prev.config.mode === "controlled";
    const isControlled = config.enabled && config.mode === "controlled";
    set((state) => {
      const pausedByHuman = !config.enabled && state.pausedByHuman;
      const operating = config.enabled ? state.operating : false;
      const activeAppName = config.enabled || pausedByHuman ? state.activeAppName : null;
      const activeAppId = config.enabled || pausedByHuman ? state.activeAppId : null;
      const keepPreview = config.enabled || pausedByHuman;
      const mode: ComputerMode = config.enabled
        ? config.mode
        : pausedByHuman
          ? state.mode
          : "off";
      return {
        config,
        mode,
        operating,
        activeAppName,
        activeAppId,
        ...(keepPreview ? {} : CLEARED_PREVIEW_STATE),
        pausedByHuman,
        resumeMode: config.enabled ? "off" : state.resumeMode,
        visible: computeVisible(pausedByHuman, activeAppName, operating, state.error),
      };
    });
    if (!isControlled && (wasControlled || safetyArmed)) {
      safetyArmGen += 1;
      safetyArmed = false;
      void computerSafetyStop();
    } else if (isControlled && safetyArmed) {
      if (isComputerSafetyHelperOwned()) {
        disarmSafetyIfArmed();
      } else if (
        prev.config.pointer_pause !== config.pointer_pause ||
        prev.config.double_esc_abort !== config.double_esc_abort
      ) {
        void computerSafetyConfigure({
          pointerPause: config.pointer_pause,
          doubleEscAbort: config.double_esc_abort,
        });
      }
    } else if (isControlled && (prev.operating || prev.activeAppName !== null) && !prev.pausedByHuman) {
      armSafetyIfControlled(config);
    }
  },

  setActiveApp(app) {
    mutationSeq += 1;
    set((state) => {
      const activeAppName =
        app.appName !== undefined ? app.appName : state.activeAppName;
      const activeAppId = app.appId !== undefined ? app.appId : state.activeAppId;
      const previewThumbnailUrl =
        app.previewThumbnailUrl !== undefined
          ? safeThumbnailUrl(app.previewThumbnailUrl)
          : state.previewThumbnailUrl;
      const operating = activeAppName !== null;
      return {
        operating,
        activeAppName,
        activeAppId,
        previewThumbnailUrl,
        visible: computeVisible(state.pausedByHuman, activeAppName, operating, state.error),
      };
    });
    syncOperationSafety(get());
  },

  applyOverlayMode(mode) {
    mutationSeq += 1;
    set((state) => {
      const operating = mode === "off" ? false : state.operating;
      return {
        mode,
        operating,
        // Overlay events are display hints, never authorization to resume a stronger mode.
        visible: computeVisible(state.pausedByHuman, state.activeAppName, operating, state.error),
      };
    });
    const next = get();
    if (mode === "off") {
      disarmSafetyIfArmed();
    } else if (next.operating && !next.pausedByHuman) {
      armSafetyIfControlled(next.config);
    }
  },

  applyOverlayCommand(payload) {
    const parsed = parseOverlayCommandEvent(payload);
    if (!parsed) return;
    mutationSeq += 1;
    const rawObj = isRecord(payload) ? payload : null;
    const cmdObj = rawObj && isRecord(rawObj.command) ? rawObj.command : rawObj;

    const incomingName =
      readOptionalString(rawObj?.active_app_name) ??
      readOptionalString(rawObj?.app_name) ??
      readOptionalString(cmdObj?.active_app_name) ??
      readOptionalString(cmdObj?.app_name);
    const incomingId =
      readOptionalString(rawObj?.app_id) ?? readOptionalString(cmdObj?.app_id);
    const incomingThumb =
      safeThumbnailUrl(rawObj?.preview_thumbnail_url) ??
      safeThumbnailUrl(cmdObj?.preview_thumbnail_url);

    set((state) => {
      const nextMode = parsed.mode ?? state.mode;
      const isClear = parsed.command.kind === "clear";
      const operating = !isClear;
      const activeAppName = isClear ? null : incomingName ?? state.activeAppName;
      const activeAppId = isClear ? null : incomingId ?? state.activeAppId;
      const previewThumbnailUrl = isClear ? null : incomingThumb ?? state.previewThumbnailUrl;
      return {
        mode: nextMode,
        operating,
        activeAppName,
        activeAppId,
        previewThumbnailUrl,
        visible: computeVisible(state.pausedByHuman, activeAppName, operating, state.error),
      };
    });
    syncOperationSafety(get());
  },

  applyPreviewThumbnail(payload) {
    set((s) => (s.stopping || s.pausedByHuman || (!s.operating && (!s.config.enabled || s.config.mode === "off")) ? s : reducePreviewThumbnail(s, payload) ?? s));
  },
  applyTccStatus(payload) {
    const p = parseTccStatus(payload);
    if (p) set({ tccStatus: p });
  },
  clearTccError() {
    set((state) => {
      if (!state.tccStatus || (!state.tccStatus.helper_error && !state.tccStatus.pane_open_error)) return state;
      const { helper_error: _helperErr, pane_open_error: _paneErr, ...rest } = state.tccStatus;
      return { tccStatus: rest };
    });
  },
  handleInterrupted() {
    mutationSeq += 1;
    set((state) => ({
      pauseReason: state.pausedByHuman ? state.pauseReason : "Action interrupted",
    }));
  },

  async pause(reason = "Paused by user") {
    const { busy, config, pausedByHuman } = get();
    if (busy) {
      pendingTakeover ??= { stop: false, reason };
      return;
    }
    if (pausedByHuman) return;
    const writeGen = beginComputerConfigWrite();
    mutationSeq += 1;
    set({ busy: true, error: null });
    try {
      // The gateway checks this setting again after approval. Local hooks alone
      // cannot prevent execution. A restart during a pause must leave it off.
      const saved = await disableControl(config);
      safetyArmGen += 1;
      safetyArmed = false;
      if (!isComputerConfigWriteCurrent(writeGen)) return;
      set({
        config: saved,
        operating: false,
        resumeMode: config.mode,
        pausedByHuman: true,
        pauseReason: reason,
        ...CLEARED_PREVIEW_STATE,
        visible: true,
      });
      commitComputerConfig(saved, writeGen, "control");
      await Promise.allSettled([computerSafetyStop(), computerOverlayClear()]);
    } catch (failure) {
      if (isComputerConfigWriteCurrent(writeGen)) set({ error: toFailure(failure).message, visible: true });
    } finally {
      mutationSeq += 1;
      await finishControlChange();
    }
  },

  async resume() {
    const { busy, config, pausedByHuman, resumeMode } = get();
    if (busy || !pausedByHuman || resumeMode === "off") return;
    const writeGen = beginComputerConfigWrite();
    mutationSeq += 1;
    set({ busy: true, error: null });
    let attemptedEnable = false;
    try {
      if (hasComputerSafetyBridge() && !isComputerSafetyHelperOwned()) {
        await startSafety(config);
      }
      if (pendingTakeover || !isComputerConfigWriteCurrent(writeGen)) {
        safetyArmGen += 1;
        safetyArmed = false;
        void computerSafetyStop();
        return;
      }
      attemptedEnable = true;
      const saved = await api.updateComputerConfig({ ...config, enabled: true, mode: resumeMode });
      if (!saved.enabled || saved.mode !== resumeMode) throw new Error("Computer control could not resume.");
      const takeover = pendingTakeover as { stop: boolean; reason?: string } | null;
      if (takeover?.stop || !isComputerConfigWriteCurrent(writeGen)) {
        safetyArmGen += 1; safetyArmed = false; void computerSafetyStop(); return;
      }
      if (takeover) { set({ config: saved, mode: saved.mode, pausedByHuman: false, resumeMode: "off", pauseReason: null }); return; }
      // The helper may have released control during the write. A failed start
      // must take the same rollback path as a lost enable response.
      if (saved.mode === "controlled" && !safetyArmed && hasComputerSafetyBridge() && !isComputerSafetyHelperOwned()) {
        await startSafety(saved);
        const afterSafety = pendingTakeover as { stop: boolean; reason?: string } | null;
        if (afterSafety?.stop || !isComputerConfigWriteCurrent(writeGen)) {
          safetyArmGen += 1; safetyArmed = false; void computerSafetyStop(); return;
        }
        if (afterSafety) { set({ config: saved, mode: saved.mode, pausedByHuman: false, resumeMode: "off", pauseReason: null }); return; }
      }
      set({
        config: saved,
        mode: saved.mode,
        operating: true,
        pausedByHuman: false,
        resumeMode: "off",
        pauseReason: null,
        visible: true,
      });
      commitComputerConfig(saved, writeGen, "control");
    } catch (failure) {
      if (attemptedEnable) {
        if (!isComputerConfigWriteCurrent(writeGen)) {
          safetyArmGen += 1; safetyArmed = false; void computerSafetyStop(); return;
        }
        // The service may have committed the enable before its response was lost.
        try {
          const saved = await disableControl(config);
          safetyArmGen += 1;
          safetyArmed = false;
          if (!isComputerConfigWriteCurrent(writeGen)) return;
          set({ config: saved, operating: false, pausedByHuman: true });
          void computerSafetyStop();
        } catch {
          safetyArmGen += 1;
          safetyArmed = false;
          if (!isComputerConfigWriteCurrent(writeGen)) return;
          set({
            operating: false,
            pausedByHuman: false,
            resumeMode: "off",
            visible: true,
            error: "Computer control state is unknown. Press Stop to retry.",
          });
          return;
        }
      } else {
        safetyArmGen += 1;
        safetyArmed = false;
      }
      if (isComputerConfigWriteCurrent(writeGen)) set({ error: toFailure(failure).message });
    } finally {
      mutationSeq += 1;
      await finishControlChange();
    }
  },

  async stopPanic(fromShell = false) {
    // Release native input immediately, even when a service write stalls or fails.
    safetyArmGen += 1;
    safetyArmed = false;
    if (!fromShell) void computerSafetyPanicStop();
    void computerOverlayClear();
    if (get().busy) {
      if (!get().stopping) { beginComputerStop(); set({ stopping: true, ...CLEARED_PREVIEW_STATE }); pendingTakeover = { stop: true }; }
      return;
    }
    const stopGen = beginComputerStop();
    mutationSeq += 1;
    set({ busy: true, stopping: true, error: null, ...CLEARED_PREVIEW_STATE });
    try {
      const saved = await disableControl(get().config);
      if (!isComputerConfigWriteCurrent(stopGen)) { set({ stopping: false }); return; }
      set({
        config: saved,
        mode: "off",
        operating: false,
        pausedByHuman: false,
        resumeMode: "off",
        pauseReason: null,
        activeAppName: null,
        activeAppId: null,
        stopping: false,
        ...CLEARED_PREVIEW_STATE,
        visible: false,
      });
      commitComputerConfig(saved, stopGen, "control");
    } catch (failure) {
      set({ stopping: false, error: toFailure(failure).message, visible: true });
    } finally {
      mutationSeq += 1;
      await finishControlChange(true);
    }
  },

  reset() {
    pendingTakeover = null;
    disarmSafetyIfArmed();
    invalidateHelperOwnershipProbe();
    resetComputerConfigSync();
    safetyArmGen += 1;
    safetyArmed = false;
    mutationSeq += 1;
    set({
      visible: false,
      operating: false,
      activeAppName: null,
      activeAppId: null,
      mode: "off",
      config: { ...DEFAULT_CONFIG },
      pausedByHuman: false,
      resumeMode: "off",
      pauseReason: null,
      ...CLEARED_PREVIEW_STATE,
      tccStatus: null,
      busy: false,
      stopping: false,
      error: null,
    });
  },
}));

subscribeComputerConfigSync((event) => {
  if (event.kind === "config_committed" && event.source === "plugins") {
    useComputerControlStore.getState().syncConfig(event.config);
  }
});

export interface UseComputerControlOptions {
  disableTauriBridge?: boolean;
  disableConfigSync?: boolean;
}

export function useComputerControl(options: UseComputerControlOptions = {}): ComputerControlState {
  const { disableTauriBridge = false, disableConfigSync = false } = options;
  const state = useComputerControlStore();

  useEffect(() => {
    if (disableConfigSync) return;
    let cancelled = false;

    const fetchConfig = (fromUpdateEvent: boolean) => {
      const seqAtStart = mutationSeq;
      const genAtStart = getComputerConfigGen();
      void api.computerConfig().then((cfg) => {
        const current = useComputerControlStore.getState();
        if (cancelled || seqAtStart !== mutationSeq || genAtStart !== getComputerConfigGen() || current.busy || current.stopping) return;
        if (!fromUpdateEvent) {
          const alreadyActiveLocally =
            current.visible || current.config.enabled || current.pausedByHuman || current.activeAppName !== null;
          if (!cfg.enabled && alreadyActiveLocally) return;
        }
        current.syncConfig(cfg);
      }).catch(() => undefined);
    };

    if (hasComputerSafetyBridge()) {
      const applyProbe = captureHelperOwnershipProbe();
      void api.computerPermissions()
        .then((perms) => { if (!cancelled) applyProbe(Boolean(perms.helper_installed)); })
        .catch(() => undefined);
    }
    fetchConfig(false);
    const onPluginsUpdated = () => fetchConfig(true);
    window.addEventListener("orbyn:plugins-updated", onPluginsUpdated);
    return () => {
      cancelled = true;
      window.removeEventListener("orbyn:plugins-updated", onPluginsUpdated);
    };
  }, [disableConfigSync]);

  const active =
    state.visible ||
    (state.config.enabled && state.config.mode !== "off") ||
    state.pausedByHuman ||
    state.activeAppName !== null;
  const doubleEscEnabled = active && state.config.double_esc_abort;

  useEffect(() => {
    if (!doubleEscEnabled) return;
    return installDoubleEscListener(() => {
      void useComputerControlStore.getState().stopPanic();
    });
  }, [doubleEscEnabled]);

  useEffect(() => {
    if (disableTauriBridge) return;
    const s = useComputerControlStore.getState();
    const off = [
      listenBridgeEvent(OVERLAY_MODE_EVENT, (p) => { const m = parseOverlayModePayload(p); if (m === "guide_only" || m === "controlled") s.applyOverlayMode(m); }),
      listenBridgeEvent(OVERLAY_COMMAND_EVENT, (p) => s.applyOverlayCommand(p)),
      listenBridgeEvent(COMPUTER_PAUSED_EVENT, (p) => void s.pause((isRecord(p) ? readOptionalString(p.message) : null) ?? DEFAULT_PAUSE_REASON)),
      listenBridgeEvent(COMPUTER_INTERRUPTED_EVENT, () => s.handleInterrupted()),
      listenBridgeEvent(COMPUTER_ABORTED_EVENT, () => void s.stopPanic(true)),
      listenBridgeEvent(COMPUTER_PREVIEW_THUMBNAIL_EVENT, (p) => s.applyPreviewThumbnail(p)),
      listenBridgeEvent(COMPUTER_TCC_UPDATED_EVENT, (p) => s.applyTccStatus(p)),
    ];
    return () => { for (const u of off) u(); };
  }, [disableTauriBridge]);

  return state;
}
