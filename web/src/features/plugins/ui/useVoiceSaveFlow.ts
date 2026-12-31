import { useEffect, useRef, useState, type RefObject } from "react";
import type { LiveTalkerProvider, VoiceConfig, VoiceRoutingMode } from "../../../api/types";
import { requireChiefChat, useLiveVoiceCallStore } from "../../voice";
import type { ApiFailure } from "../api";
import { usePluginsStore } from "../state/pluginsStore";
import { useSaveControlFocus } from "./useSaveControlFocus";

export type VoiceSaveControl =
  | "engine" | "live_provider" | "routing_mode" | "fast_model"
  | "mode" | "hotkey" | "floating_pill" | "tts_replies" | "include_active_window_default";

export interface VoiceSaveFailure {
  control: VoiceSaveControl;
  controlLabel: string;
  message: string;
  buildPayload: (current: VoiceConfig) => VoiceConfig;
  routingMode?: VoiceRoutingMode;
}

function clearStoreErrorIf(expected: ApiFailure | null) {
  if (expected) usePluginsStore.setState((s) => (s.error === expected ? { error: null } : s));
}

function syncSettled(saved: VoiceConfig | null, isLatest: boolean, onSuccess?: (s: VoiceConfig) => void, onFailure?: () => void) {
  if (!isLatest) return;
  if (saved) { onSuccess?.(saved); return; }
  onFailure?.();
  clearStoreErrorIf(usePluginsStore.getState().error);
}

export function useVoiceSaveFlow(params: {
  voice: VoiceConfig; saving: boolean;
  controlRefFor: (control: VoiceSaveControl) => RefObject<HTMLElement | null>;
  refreshLiveStatus: (provider: LiveTalkerProvider) => unknown;
  setLiveProvider: (provider: LiveTalkerProvider) => void;
}) {
  const { voice, saving, controlRefFor, refreshLiveStatus, setLiveProvider } = params;
  const saveVoiceConfig = usePluginsStore((state) => state.saveVoiceConfig);
  const [saveFailure, setSaveFailure] = useState<VoiceSaveFailure | null>(null);
  const [retryingSave, setRetryingSave] = useState(false);
  const [voiceSavePending, setVoiceSavePending] = useState(false);
  const [pendingControl, setPendingControl] = useState<VoiceSaveControl | null>(null);
  const [suppressedStoreError, setSuppressedStoreError] = useState<ApiFailure | null>(null);
  const [saveStatusNotice, setSaveStatusNotice] = useState("");
  const mountedRef = useRef(true);
  const saveSeqRef = useRef(0);
  const pendingSeqRef = useRef<number | null>(null);
  const dismissedSeqsRef = useRef<Set<number>>(new Set());
  const suppressedStoreErrorRef = useRef<ApiFailure | null>(null);
  const { beginPending } = useSaveControlFocus(voiceSavePending || saving);

  const resetUi = () => { setVoiceSavePending(false); setRetryingSave(false); setPendingControl(null); };

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearStoreErrorIf(suppressedStoreErrorRef.current);
      suppressedStoreErrorRef.current = null;
    };
  }, []);

  const executeVoiceSave = async (opts: {
    control: VoiceSaveControl; controlLabel: string; buildPayload: (current: VoiceConfig) => VoiceConfig;
    routingMode?: VoiceRoutingMode; targetEl: HTMLElement | null; isRetry?: boolean;
    beforeSave?: () => Promise<void> | void; onSuccess?: (saved: VoiceConfig) => void; onFailure?: () => void;
  }) => {
    const seq = ++saveSeqRef.current;
    pendingSeqRef.current = seq;
    setSaveStatusNotice("");
    if (!opts.isRetry) {
      clearStoreErrorIf(suppressedStoreErrorRef.current);
      suppressedStoreErrorRef.current = null;
      setSuppressedStoreError(null);
      setSaveFailure(null);
    }
    setPendingControl(opts.control);
    setVoiceSavePending(true);
    beginPending(opts.isRetry ? null : opts.targetEl);
    if (opts.isRetry) setRetryingSave(true);

    try {
      await opts.beforeSave?.();
      if (!mountedRef.current || seq !== saveSeqRef.current) {
        if (pendingSeqRef.current === seq) pendingSeqRef.current = null;
        const wasDismissed = dismissedSeqsRef.current.delete(seq);
        if (wasDismissed ? saveSeqRef.current === seq + 1 : seq === saveSeqRef.current) opts.onFailure?.();
        return null;
      }
      const saved = await saveVoiceConfig(opts.buildPayload(usePluginsStore.getState().overview?.voice ?? voice));
      if (pendingSeqRef.current === seq) pendingSeqRef.current = null;
      if (dismissedSeqsRef.current.delete(seq)) {
        syncSettled(saved, saveSeqRef.current === seq + 1, opts.onSuccess, opts.onFailure);
        return saved;
      }
      if (!mountedRef.current) {
        syncSettled(saved, seq === saveSeqRef.current, opts.onSuccess, opts.onFailure);
        return saved;
      }
      if (seq !== saveSeqRef.current) return saved;
      resetUi();
      if (!saved) {
        opts.onFailure?.();
        const failure = usePluginsStore.getState().error;
        suppressedStoreErrorRef.current = failure;
        setSuppressedStoreError(failure);
        setSaveFailure({
          control: opts.control, controlLabel: opts.controlLabel,
          message: failure?.message ?? "Couldn’t save voice settings.",
          buildPayload: opts.buildPayload, routingMode: opts.routingMode,
        });
        return null;
      }
      suppressedStoreErrorRef.current = null;
      setSuppressedStoreError(null);
      setSaveFailure(null);
      if (opts.isRetry) setSaveStatusNotice(`${opts.controlLabel} saved.`);
      opts.onSuccess?.(saved);
      return saved;
    } catch {
      if (pendingSeqRef.current === seq) pendingSeqRef.current = null;
      const wasDismissed = dismissedSeqsRef.current.delete(seq);
      if (wasDismissed ? saveSeqRef.current === seq + 1 : seq === saveSeqRef.current) opts.onFailure?.();
      if (mountedRef.current && seq === saveSeqRef.current) resetUi();
      return null;
    }
  };

  const changeRouting = async (next: VoiceRoutingMode, isRetry = false) => {
    const prevChiefChat = ((usePluginsStore.getState().overview?.voice ?? voice).routing_mode ?? "fast_companion") === "chief_chat";
    await executeVoiceSave({
      control: "routing_mode", controlLabel: "Voice routing mode", routingMode: next, isRetry,
      targetEl: controlRefFor("routing_mode").current,
      beforeSave: async () => {
        if (next === "chief_chat") requireChiefChat(true);
        const call = useLiveVoiceCallStore.getState();
        if (call.active) await call.stopCall();
      },
      buildPayload: (cur) => ({ ...cur, routing_mode: next, ...(next === "chief_chat" ? { live_provider: "local_hybrid" as const } : {}) }),
      onSuccess: (saved) => requireChiefChat(saved.routing_mode === "chief_chat"),
      onFailure: () => requireChiefChat(prevChiefChat),
    });
  };

  const retrySaveFailure = () => {
    if (!saveFailure || retryingSave) return;
    if (saveFailure.control === "routing_mode") { void changeRouting(saveFailure.routingMode ?? "fast_companion", true); return; }
    void executeVoiceSave({
      ...saveFailure, targetEl: controlRefFor(saveFailure.control).current, isRetry: true,
      onSuccess: saveFailure.control === "live_provider"
        ? (saved) => { setLiveProvider(saved.live_provider); void refreshLiveStatus(saved.live_provider); } : undefined,
    });
  };

  const dismissSaveFailure = () => {
    const pendingSeq = pendingSeqRef.current;
    if (pendingSeq !== null) { dismissedSeqsRef.current.add(pendingSeq); pendingSeqRef.current = null; saveSeqRef.current += 1; }
    clearStoreErrorIf(suppressedStoreErrorRef.current);
    suppressedStoreErrorRef.current = null;
    setSuppressedStoreError(null);
    resetUi();
    setSaveFailure(null);
    setSaveStatusNotice("Save error dismissed.");
  };

  return {
    saveFailure, retryingSave, voiceSavePending, pendingControl, suppressedStoreError,
    saveStatusNotice, executeVoiceSave, changeRouting, retrySaveFailure, dismissSaveFailure,
  };
}
