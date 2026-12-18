import { useEffect } from "react";
import { create } from "zustand";
import { bridge } from "../../../api/bridge";
import { api } from "../../../api/client";
import type { ComputerMode, ComputerUseConfig } from "../../../api/types";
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
} as const;

const DEFAULT_CONFIG: ComputerUseConfig = {
  enabled: false,
  mode: "off",
  pointer_pause: true,
  double_esc_abort: true,
};

const DEFAULT_PAUSE_REASON = "Pointer movement or key input paused agent control";

type TauriEventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

export interface ComputerControlState {
  visible: boolean;
  activeAppName: string | null;
  activeAppId: string | null;
  mode: ComputerMode;
  config: ComputerUseConfig;
  pausedByHuman: boolean;
  pauseReason: string | null;
  previewThumbnailUrl: string | null;
  busy: boolean;
  error: string | null;
  syncConfig(config: ComputerUseConfig): void;
  setActiveApp(app: {
    appId?: string | null;
    appName?: string | null;
    previewThumbnailUrl?: string | null;
  }): void;
  applyOverlayMode(mode: ComputerMode): void;
  applyOverlayCommand(payload: unknown): void;
  handlePausedByHuman(message?: string | null): void;
  handleInterrupted(): void;
  handleAborted(): void;
  pause(): Promise<void>;
  resume(): Promise<void>;
  stopPanic(): Promise<void>;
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

function unwrapEventPayload(message: unknown): unknown {
  if (isRecord(message) && "payload" in message) {
    return message.payload;
  }
  return message;
}

function computeVisible(
  config: ComputerUseConfig,
  pausedByHuman: boolean,
  activeAppName: string | null,
): boolean {
  return (config.enabled && config.mode !== "off") || pausedByHuman || activeAppName !== null;
}

function getBridge(): TauriEventBridge | undefined {
  if (typeof window === "undefined") return undefined;
  return bridge() as TauriEventBridge | undefined;
}

async function invokeBridge(command: string, args?: Record<string, unknown>): Promise<void> {
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return;
  try {
    await Promise.resolve(internals.invoke.call(internals, command, args));
  } catch {
    // Desktop command failures should not trap the UI controls in a stale busy state.
  }
}

/**
 * Subscribes to a Tauri event via `window.__TAURI_INTERNALS__` without `@tauri-apps/*`.
 * Matches `permissionsBridge.ts` (`target: { kind: "Any" }`) and safely no-ops in Vitest/browsers.
 */
function listenComputerEvent(
  eventName: string,
  handler: (payload: unknown) => void,
): () => void {
  const internals = getBridge();
  const invoke = internals?.invoke;
  const transform = internals?.transformCallback;
  if (typeof invoke !== "function" || typeof transform !== "function") {
    return () => undefined;
  }

  let disposed = false;
  let unregistered = false;
  let resolvedEventId: number | null = null;

  const callbackId = transform.call(internals, (message) => {
    if (disposed) return;
    handler(unwrapEventPayload(message));
  });

  const unregisterCallback = internals?.unregisterCallback;
  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    if (typeof unregisterCallback === "function") {
      try {
        unregisterCallback.call(internals, callbackId);
      } catch {
        // Ignore bridge cleanup errors after disposal.
      }
    }
  };

  const detach = (eventId: number) => {
    unregister();
    void Promise.resolve(
      invoke.call(internals, "plugin:event|unlisten", { event: eventName, eventId }),
    ).catch(() => undefined);
  };

  void Promise.resolve(
    invoke.call(internals, "plugin:event|listen", {
      event: eventName,
      target: { kind: "Any" },
      handler: callbackId,
    }),
  )
    .then((result) => {
      const eventId = typeof result === "number" ? result : callbackId;
      if (disposed) {
        detach(eventId);
      } else {
        resolvedEventId = eventId;
      }
    })
    .catch(() => {
      unregister();
    });

  return () => {
    if (disposed) return;
    disposed = true;
    if (resolvedEventId !== null) {
      detach(resolvedEventId);
    } else {
      unregister();
    }
  };
}

let mutationSeq = 0;

export const useComputerControlStore = create<ComputerControlState>((set, get) => ({
  visible: false,
  activeAppName: null,
  activeAppId: null,
  mode: "off",
  config: { ...DEFAULT_CONFIG },
  pausedByHuman: false,
  pauseReason: null,
  previewThumbnailUrl: null,
  busy: false,
  error: null,

  syncConfig(config) {
    mutationSeq += 1;
    set((state) => {
      const mode: ComputerMode = config.enabled
        ? config.mode
        : state.pausedByHuman || state.activeAppName !== null
          ? state.mode
          : "off";
      return {
        config,
        mode,
        visible: computeVisible(config, state.pausedByHuman, state.activeAppName),
      };
    });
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
      return {
        activeAppName,
        activeAppId,
        previewThumbnailUrl,
        visible: computeVisible(state.config, state.pausedByHuman, activeAppName),
      };
    });
  },

  applyOverlayMode(mode) {
    mutationSeq += 1;
    set((state) => ({
      mode,
      config: state.config.enabled ? { ...state.config, mode } : state.config,
      visible: computeVisible(
        state.config.enabled ? { ...state.config, mode } : state.config,
        state.pausedByHuman,
        state.activeAppName,
      ),
    }));
  },

  applyOverlayCommand(payload) {
    mutationSeq += 1;
    const parsed = parseOverlayCommandEvent(payload);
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
      const nextMode = parsed?.mode ?? state.mode;
      const isClear = parsed?.command.kind === "clear";
      const activeAppName = isClear ? state.activeAppName : incomingName ?? state.activeAppName;
      const activeAppId = isClear ? state.activeAppId : incomingId ?? state.activeAppId;
      const previewThumbnailUrl = isClear ? null : incomingThumb ?? state.previewThumbnailUrl;
      return {
        mode: nextMode,
        activeAppName,
        activeAppId,
        previewThumbnailUrl,
        visible: computeVisible(state.config, state.pausedByHuman, activeAppName),
      };
    });
  },

  handlePausedByHuman(message) {
    mutationSeq += 1;
    const trimmed = readOptionalString(message);
    set({
      pausedByHuman: true,
      pauseReason: trimmed ?? DEFAULT_PAUSE_REASON,
      visible: true,
    });
  },

  handleInterrupted() {
    mutationSeq += 1;
    set((state) => ({
      pauseReason: state.pausedByHuman ? state.pauseReason : "Action interrupted",
    }));
  },

  handleAborted() {
    mutationSeq += 1;
    set((state) => ({
      config: { ...state.config, enabled: false, mode: "off" },
      mode: "off",
      pausedByHuman: false,
      pauseReason: null,
      activeAppName: null,
      activeAppId: null,
      previewThumbnailUrl: null,
      error: null,
      visible: false,
    }));
  },

  async pause() {
    if (get().busy) return;
    mutationSeq += 1;
    set({ busy: true, error: null });
    await Promise.allSettled([
      invokeBridge("computer_safety_stop"),
      invokeBridge("computer_overlay_clear"),
    ]);
    set((state) => ({
      busy: false,
      pausedByHuman: true,
      pauseReason: state.pauseReason ?? "Paused by user",
      visible: true,
    }));
  },

  async resume() {
    if (get().busy) return;
    mutationSeq += 1;
    set({ busy: true, error: null });
    await invokeBridge("computer_safety_start", {});
    set((state) => ({
      busy: false,
      pausedByHuman: false,
      pauseReason: null,
      visible: computeVisible(state.config, false, state.activeAppName),
    }));
  },

  async stopPanic() {
    if (get().busy) return;
    mutationSeq += 1;
    const current = get().config;
    set({ busy: true, error: null });

    await Promise.allSettled([
      invokeBridge("computer_safety_panic_stop"),
      invokeBridge("computer_overlay_clear"),
    ]);

    let nextError: string | null = null;
    try {
      await api.updateComputerConfig({
        enabled: false,
        mode: "off",
        pointer_pause: current.pointer_pause,
        double_esc_abort: current.double_esc_abort,
      });
    } catch (failure) {
      nextError = toFailure(failure).message;
    }

    set((state) => ({
      busy: false,
      error: nextError,
      config: { ...state.config, enabled: false, mode: "off" },
      mode: "off",
      pausedByHuman: false,
      pauseReason: null,
      activeAppName: null,
      activeAppId: null,
      previewThumbnailUrl: null,
      visible: false,
    }));
  },

  reset() {
    mutationSeq += 1;
    set({
      visible: false,
      activeAppName: null,
      activeAppId: null,
      mode: "off",
      config: { ...DEFAULT_CONFIG },
      pausedByHuman: false,
      pauseReason: null,
      previewThumbnailUrl: null,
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
      void api
        .computerConfig()
        .then((cfg) => {
          if (cancelled || seqAtStart !== mutationSeq) return;
          const current = useComputerControlStore.getState();
          if (!fromUpdateEvent) {
            const alreadyActiveLocally =
              current.visible ||
              current.config.enabled ||
              current.pausedByHuman ||
              current.activeAppName !== null;
            if (!cfg.enabled && alreadyActiveLocally) return;
          }
          current.syncConfig(cfg);
        })
        .catch(() => undefined);
    };

    fetchConfig(false);
    const onPluginsUpdated = () => {
      fetchConfig(true);
    };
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
    const store = useComputerControlStore.getState();

    const unlistenMode = listenComputerEvent(OVERLAY_MODE_EVENT, (payload) => {
      const mode = parseOverlayModePayload(payload);
      if (mode === "guide_only" || mode === "controlled") {
        store.applyOverlayMode(mode);
      }
    });

    const unlistenCommand = listenComputerEvent(OVERLAY_COMMAND_EVENT, (payload) => {
      store.applyOverlayCommand(payload);
    });

    const unlistenPaused = listenComputerEvent(COMPUTER_PAUSED_EVENT, (payload) => {
      const msg = isRecord(payload) ? readOptionalString(payload.message) : null;
      store.handlePausedByHuman(msg);
    });

    const unlistenInterrupted = listenComputerEvent(COMPUTER_INTERRUPTED_EVENT, () => {
      store.handleInterrupted();
    });

    const unlistenAborted = listenComputerEvent(COMPUTER_ABORTED_EVENT, () => {
      store.handleAborted();
    });

    return () => {
      unlistenMode();
      unlistenCommand();
      unlistenPaused();
      unlistenInterrupted();
      unlistenAborted();
    };
  }, [disableTauriBridge]);

  return state;
}
