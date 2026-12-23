import { useEffect } from "react";
import { create } from "zustand";
import { api } from "../../../api/client";
import type { ComputerMode, ComputerUseConfig } from "../../../api/types";
import {
  computerOverlayClear,
  computerSafetyConfigure,
  computerSafetyPanicStop,
  computerSafetyStart,
  computerSafetyStop,
  hasComputerSafetyBridge,
  isComputerSafetyHelperOwned,
  listenComputerEvent,
  setComputerSafetyHelperOwned,
  subscribeComputerSafetyHelperOwned,
} from "./computerSafety";
import {
  COMPUTER_PREVIEW_THUMBNAIL_EVENT, COMPUTER_TCC_UPDATED_EVENT,
  parsePreviewThumbnail, parseTccStatus, type TccCompanionStatus,
} from "./computerTccBridge";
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

export interface ComputerControlState {
  visible: boolean;
  operating: boolean;
  activeAppName: string | null;
  activeAppId: string | null;
  mode: ComputerMode;
  config: ComputerUseConfig;
  pausedByHuman: boolean;
  resumeMode: ComputerMode;
  pauseReason: string | null;
  previewThumbnailUrl: string | null;
  previewMasked: boolean;
  previewMaskedReason: string | null;
  tccStatus: TccCompanionStatus | null;
  busy: boolean;
  error: string | null;
  syncConfig(config: ComputerUseConfig): void;
  setActiveApp(app: { appId?: string | null; appName?: string | null; previewThumbnailUrl?: string | null }): void;
  applyOverlayMode(mode: ComputerMode): void;
  applyOverlayCommand(payload: unknown): void;
  applyPreviewThumbnail(payload: unknown): void;
  applyTccStatus(payload: unknown): void;
  handleInterrupted(): void;
  pause(reason?: string): Promise<void>;
  resume(): Promise<void>;
  stopPanic(fromShell?: boolean): Promise<void>;
  reset(): void;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readOptionalString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function safeThumbnailUrl(value: unknown): string | null {
  const str = readOptionalString(value);
  return str && str.startsWith("data:image/") ? str : null;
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

function armSafetyIfControlled(config: ComputerUseConfig): void {
  if (!config.enabled || config.mode !== "controlled" || safetyArmed || isComputerSafetyHelperOwned()) return;
  const gen = ++safetyArmGen;
  safetyArmed = true;
  void computerSafetyStart(
    {
      pointerPause: config.pointer_pause,
      doubleEscAbort: config.double_esc_abort,
    },
    { throwOnError: true },
  ).catch(() => {
    if (safetyArmGen === gen) safetyArmed = false;
  });
}

function disarmSafetyIfArmed(): void {
  if (!safetyArmed) return;
  safetyArmGen += 1;
  safetyArmed = false;
  void computerSafetyStop();
}

subscribeComputerSafetyHelperOwned((owned) => {
  if (owned) disarmSafetyIfArmed();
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
  previewThumbnailUrl: null,
  previewMasked: false,
  previewMaskedReason: null,
  tccStatus: null,
  busy: false,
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
      const previewThumbnailUrl = config.enabled || pausedByHuman ? state.previewThumbnailUrl : null;
      const mode: ComputerMode = config.enabled
        ? config.mode
        : pausedByHuman || activeAppName !== null
          ? state.mode
          : "off";
      return {
        config,
        mode,
        operating,
        activeAppName,
        activeAppId,
        previewThumbnailUrl,
        previewMasked: config.enabled || pausedByHuman ? state.previewMasked : false,
        previewMaskedReason: config.enabled || pausedByHuman ? state.previewMaskedReason : null,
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
    const next = get();
    if (next.operating && !next.pausedByHuman) {
      armSafetyIfControlled(next.config);
    } else if (!next.operating) {
      disarmSafetyIfArmed();
    }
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
    const next = get();
    if (next.operating && !next.pausedByHuman) {
      armSafetyIfControlled(next.config);
    } else if (!next.operating) {
      disarmSafetyIfArmed();
    }
  },

  applyPreviewThumbnail(payload) {
    const p = parsePreviewThumbnail(payload);
    if (!p) return;
    set((s) =>
      !p.awake
        ? { previewThumbnailUrl: null, previewMasked: false, previewMaskedReason: null }
        : p.masked
          ? { previewThumbnailUrl: null, previewMasked: true, previewMaskedReason: p.masked_reason }
          : { previewThumbnailUrl: p.data_url ?? s.previewThumbnailUrl, previewMasked: false, previewMaskedReason: null, activeAppName: s.operating ? (p.app_name ?? s.activeAppName) : s.activeAppName },
    );
  },
  applyTccStatus(payload) {
    const p = parseTccStatus(payload);
    if (p) set({ tccStatus: p });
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
    mutationSeq += 1;
    set({ busy: true, error: null });
    try {
      // The gateway checks this setting again after approval. Local hooks alone
      // cannot prevent execution. A restart during a pause must leave it off.
      const saved = await disableControl(config);
      safetyArmGen += 1;
      safetyArmed = false;
      set({
        config: saved,
        operating: false,
        resumeMode: config.mode,
        pausedByHuman: true,
        pauseReason: reason,
        visible: true,
      });
      await Promise.allSettled([computerSafetyStop(), computerOverlayClear()]);
    } catch (failure) {
      set({ error: toFailure(failure).message, visible: true });
    } finally {
      mutationSeq += 1;
      await finishControlChange();
    }
  },

  async resume() {
    const { busy, config, pausedByHuman, resumeMode } = get();
    if (busy || !pausedByHuman || resumeMode === "off") return;
    mutationSeq += 1;
    set({ busy: true, error: null });
    let attemptedEnable = false;
    try {
      if (hasComputerSafetyBridge() && !isComputerSafetyHelperOwned()) {
        const gen = ++safetyArmGen;
        await computerSafetyStart(
          { pointerPause: config.pointer_pause, doubleEscAbort: config.double_esc_abort },
          { throwOnError: true },
        );
        if (safetyArmGen === gen) safetyArmed = true;
      }
      if (pendingTakeover) {
        safetyArmGen += 1;
        safetyArmed = false;
        void computerSafetyStop();
        return;
      }
      attemptedEnable = true;
      const saved = await api.updateComputerConfig({ ...config, enabled: true, mode: resumeMode });
      if (!saved.enabled || saved.mode !== resumeMode) throw new Error("Computer control could not resume.");
      set({
        config: saved,
        mode: saved.mode,
        operating: true,
        pausedByHuman: false,
        resumeMode: "off",
        pauseReason: null,
        visible: true,
      });
    } catch (failure) {
      if (attemptedEnable) {
        // The service may have committed the enable before its response was lost.
        try {
          const saved = await disableControl(config);
          safetyArmGen += 1;
          safetyArmed = false;
          set({ config: saved, operating: false, pausedByHuman: true });
          void computerSafetyStop();
        } catch {
          safetyArmGen += 1;
          safetyArmed = false;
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
      set({ error: toFailure(failure).message });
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
      pendingTakeover = { stop: true };
      return;
    }
    mutationSeq += 1;
    set({ busy: true, error: null });
    try {
      const saved = await disableControl(get().config);
      set({
        config: saved,
        mode: "off",
        operating: false,
        pausedByHuman: false,
        resumeMode: "off",
        pauseReason: null,
        activeAppName: null,
        activeAppId: null,
        previewThumbnailUrl: null,
        previewMasked: false,
        previewMaskedReason: null,
        visible: false,
      });
    } catch (failure) {
      set({ error: toFailure(failure).message, visible: true });
    } finally {
      mutationSeq += 1;
      await finishControlChange(true);
    }
  },

  reset() {
    pendingTakeover = null;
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
      previewThumbnailUrl: null,
      previewMasked: false,
      previewMaskedReason: null,
      tccStatus: null,
      busy: false,
      error: null,
    });
  },
}));

export function resetComputerControlStore(): void {
  useComputerControlStore.getState().reset();
}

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
      void api.computerConfig().then((cfg) => {
        if (cancelled || seqAtStart !== mutationSeq || useComputerControlStore.getState().busy) return;
        const current = useComputerControlStore.getState();
        if (!fromUpdateEvent) {
          const alreadyActiveLocally =
            current.visible || current.config.enabled || current.pausedByHuman || current.activeAppName !== null;
          if (!cfg.enabled && alreadyActiveLocally) return;
        }
        current.syncConfig(cfg);
      }).catch(() => undefined);
    };

    if (hasComputerSafetyBridge()) {
      void api.computerPermissions()
        .then((perms) => { if (!cancelled) setComputerSafetyHelperOwned(Boolean(perms.helper_installed)); })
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
    const DOUBLE_ESC_WINDOW_MS = 600;
    let lastEscapeAt = 0;
    let resetTimer: ReturnType<typeof setTimeout> | null = null;

    const clearResetTimer = () => {
      if (resetTimer !== null) {
        clearTimeout(resetTimer);
        resetTimer = null;
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.repeat || event.defaultPrevented) return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      const now = Date.now();
      if (lastEscapeAt > 0 && now - lastEscapeAt <= DOUBLE_ESC_WINDOW_MS) {
        lastEscapeAt = 0;
        clearResetTimer();
        event.preventDefault();
        void useComputerControlStore.getState().stopPanic();
        return;
      }
      lastEscapeAt = now;
      clearResetTimer();
      resetTimer = setTimeout(() => {
        resetTimer = null;
        lastEscapeAt = 0;
      }, DOUBLE_ESC_WINDOW_MS);
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      clearResetTimer();
    };
  }, [doubleEscEnabled]);

  useEffect(() => {
    if (disableTauriBridge) return;
    const s = useComputerControlStore.getState();
    const off = [
      listenComputerEvent(OVERLAY_MODE_EVENT, (p) => { const m = parseOverlayModePayload(p); if (m === "guide_only" || m === "controlled") s.applyOverlayMode(m); }),
      listenComputerEvent(OVERLAY_COMMAND_EVENT, (p) => s.applyOverlayCommand(p)),
      listenComputerEvent(COMPUTER_PAUSED_EVENT, (p) => void s.pause((isRecord(p) ? readOptionalString(p.message) : null) ?? DEFAULT_PAUSE_REASON)),
      listenComputerEvent(COMPUTER_INTERRUPTED_EVENT, () => s.handleInterrupted()),
      listenComputerEvent(COMPUTER_ABORTED_EVENT, () => void s.stopPanic(true)),
      listenComputerEvent(COMPUTER_PREVIEW_THUMBNAIL_EVENT, (p) => s.applyPreviewThumbnail(p)),
      listenComputerEvent(COMPUTER_TCC_UPDATED_EVENT, (p) => s.applyTccStatus(p)),
    ];
    return () => { for (const u of off) u(); };
  }, [disableTauriBridge]);

  return state;
}
