import { acceptsHandoff, handoffPlayback, readChiefOwner } from "./chiefHandoff";
import { expectsChiefChat, requireChiefChat, MissingChiefChat, readChiefBinding } from "./chiefChat";
import { create } from "zustand";
import { ApiFailure, api } from "../../../api/client";
import type { LiveTalkerProvider, LiveTalkerStatus, LiveTalkerStreamEvent, VoiceTurnNoticeKind } from "../../../api/types";
import { CURATED_VOICE_PRESETS } from "../../../product/voice/voiceCatalog";
import type { BotState } from "../../crew";
import { isDesktopLiveCaptureAvailable, setDesktopLiveCaptureMuted, setDesktopLiveCaptureSpeaking, startDesktopLiveCapture, stopDesktopLiveCapture } from "../api/voiceBridgeDesktop";
import {
  VOICE_LANGUAGE_OPTIONS, VOICE_SPEED_MAX, VOICE_SPEED_MIN, VOICE_SPEED_STEP,
  clampVoiceSpeed, formatVoiceSpeed, languageLabelFor, localeForLanguage,
  readLiveVoicePrefs, type StoredLiveVoicePrefs, type VoiceLanguageOption,
} from "./liveVoiceCallPrefs";
import { createVoicePicker, stopPreviewPlayback, type VoicePickerState } from "./liveVoicePicker";
import { useLiveVoiceUiStore } from "./liveVoiceUiStore";
import { useVoiceStore } from "./voiceStore";

export {
  CURATED_VOICE_PRESETS, VOICE_LANGUAGE_OPTIONS, VOICE_SPEED_MAX, VOICE_SPEED_MIN, VOICE_SPEED_STEP,
  clampVoiceSpeed, formatVoiceSpeed, languageLabelFor, localeForLanguage, type VoiceLanguageOption,
};

export type LiveCallStatus = "idle" | "connecting" | "listening" | "waiting_for_more" | "thinking" | "working_in_background" | "speaking" | "error";

export interface LiveCallTurnNotice {
  kind: VoiceTurnNoticeKind;
  message: string;
}

export function botStateForLiveCall(status: LiveCallStatus, micMuted: boolean): BotState {
  if (status === "error") return "failed";
  if (micMuted) return "idle";
  if (status === "thinking") return "thinking";
  if (status === "speaking" || status === "working_in_background") return "working";
  return status === "listening" || status === "waiting_for_more" || status === "connecting" ? "waiting" : "idle";
}

function errorText(failure: unknown): string {
  if (failure instanceof ApiFailure && failure.message.trim()) return failure.message.trim();
  if (failure instanceof Error && failure.message.trim()) return failure.message.trim();
  if (typeof failure === "string" && failure.trim()) return failure.trim();
  return "Live voice session could not be started.";
}

let callSeq = 0;
let liveStatusSeq = 0;
let muteSeq = 0;
let mountedOverlays = 0;
let liveStreamAbort: AbortController | null = null;
let stopLiveStreamFn: (() => void) | null = null;
let assistantCaptionFinal = true;
let desktopCaptureActive = false;
// A refresh must not mistake a known replacement for an orphan on reload.
let detachedChief = false;
let lastDesktopSpeaking = false;

function syncDesktopSpeaking(speaking: boolean): void {
  const next = desktopCaptureActive && speaking;
  if (next === lastDesktopSpeaking) return;
  lastDesktopSpeaking = next;
  if (isDesktopLiveCaptureAvailable()) void setDesktopLiveCaptureSpeaking(next).catch(() => undefined);
}
// Both stop commands are global. Never let a replacement start overtake one.
let pendingRelease: Promise<void> | null = null;
let pendingStart: Promise<void> | null = null;
function stopDesktopCaptureSafe(stopService = false): Promise<void> {
  desktopCaptureActive = false;
  lastDesktopSpeaking = false;
  if (!stopService && !isDesktopLiveCaptureAvailable()) return pendingRelease ?? Promise.resolve();
  const release = Promise.all([
    pendingRelease,
    isDesktopLiveCaptureAvailable() ? stopDesktopLiveCapture().catch(() => undefined) : null,
    stopService && typeof api.voiceLiveStop === "function" ? api.voiceLiveStop().catch(() => undefined) : null,
  ]).then(() => { if (pendingRelease === release) pendingRelease = null; });
  pendingRelease = release;
  return release;
}

// Both Start commands replace the current owner. An old request can execute
// after hangup, so a redial must wait through its completion and cleanup.
// Bound the UI wait without granting ownership to an overlapping operation.
async function waitForPreviousCall(): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<false>((resolve) => { timer = setTimeout(() => resolve(false), 15_000); });
  try {
    while (pendingStart || pendingRelease) {
      if (await Promise.race([pendingStart ?? pendingRelease, timeout]) === false) return false;
    }
    return true;
  } finally { clearTimeout(timer); }
}

function teardownLiveStream(): void {
  if (stopLiveStreamFn) { const stop = stopLiveStreamFn; stopLiveStreamFn = null; stop(); }
  if (liveStreamAbort) { liveStreamAbort.abort(); liveStreamAbort = null; }
  assistantCaptionFinal = true;
}

function clearLegacyVoiceArtifacts(): void {
  const voice = useVoiceStore.getState();
  if (voice.error || voice.partialText || voice.finalText || voice.phase !== "idle" || voice.paused || voice.pillOpen || !voice.autoDeliver) {
    useVoiceStore.setState({ pillOpen: false, phase: "idle", paused: false, vadActive: false, partialText: "", finalText: "", error: null, autoDeliver: true });
  }
}

export interface LiveVoiceCallState extends VoicePickerState {
  chiefChat: boolean;
  missingChief: boolean;
  chiefModel: string | null;
  resumeChief: boolean;
  pauseChief(): Promise<void>;
  changingModel: boolean;
  holdChiefInput(threadId: string): Promise<(model: string | null) => Promise<void>>;
  active: boolean;
  status: LiveCallStatus;
  sessionId: string | null;
  threadId: string | null;
  provider: LiveTalkerProvider;
  providerExplicit: boolean;
  keyConfigured: boolean;
  liveStatusLoaded: boolean;
  liveStatusError: string | null;
  micMuted: boolean;
  startedAt: number | null;
  userCaption: string;
  assistantCaption: string;
  turnNotice: LiveCallTurnNotice | null;
  announcing: boolean;
  partialSpeech: boolean;
  handoff: Extract<LiveTalkerStreamEvent, { type: "chief_handoff" }> | null;
  error: string | null;
  pickerOpen: boolean;
  refreshLiveStatus(expectedProvider?: LiveTalkerProvider): Promise<LiveTalkerStatus | null>;
  startCall(opts?: { threadId?: string; provider?: LiveTalkerProvider }): Promise<boolean>;
  stopCall(): Promise<void>;
  toggleMute(): Promise<boolean>;
  interrupt(): Promise<boolean>;
  registerOverlayMount(): () => void;
  hydrateProvider(provider: LiveTalkerProvider): void;
  setProvider(provider: LiveTalkerProvider): void;
  setPickerOpen(open: boolean): void;
  setStatus(status: LiveCallStatus): void;
  setCaptions(patch: { user?: string; assistant?: string }): void;
  reset(): void;
}

const baseState = (stored: StoredLiveVoicePrefs) => ({
  announcing: false, partialSpeech: false, handoff: null, chiefChat: false, changingModel: false, missingChief: false, chiefModel: null as string | null, resumeChief: false,
  active: false, status: "idle" as LiveCallStatus, sessionId: null as string | null, threadId: null as string | null,
  provider: "local_hybrid" as LiveTalkerProvider, providerExplicit: false, keyConfigured: false,
  liveStatusLoaded: false, liveStatusError: null as string | null, micMuted: false, startedAt: null as number | null,
  voiceId: stored.voiceId ?? "sage", speed: stored.speed ?? 1.0, language: stored.language ?? "auto",
  userCaption: "", assistantCaption: "", turnNotice: null as LiveCallTurnNotice | null, error: null as string | null,
  pickerOpen: false, catalog: [...CURATED_VOICE_PRESETS], catalogLoaded: false, previewingVoiceId: null as string | null,
});

function resetEndedCall(
  set: (partial: Partial<LiveVoiceCallState>) => void,
  extra?: Partial<LiveVoiceCallState>,
): void {
  teardownLiveStream();
  if (desktopCaptureActive) void stopDesktopCaptureSafe();
  useLiveVoiceUiStore.getState().clearSession();
  clearLegacyVoiceArtifacts();
  set({ announcing: false, partialSpeech: false, handoff: null, active: false, status: "idle", sessionId: null, threadId: null, micMuted: false, startedAt: null, userCaption: "", assistantCaption: "", turnNotice: null, pickerOpen: false, previewingVoiceId: null, ...extra });
}

function detachChief(set: (partial: Partial<LiveVoiceCallState>) => void) {
  callSeq += 1;
  liveStatusSeq += 1;
  muteSeq += 1;
  detachedChief = true;
  handoffPlayback.dispatchEvent(new Event("interrupt"));
  resetEndedCall(set, { chiefChat: false, changingModel: false, chiefModel: null, resumeChief: true });
}

async function releaseLateStart(chief: boolean, res: LiveTalkerStatus) {
  if (!chief) { void stopDesktopCaptureSafe(true); return; }
  if (desktopCaptureActive) await stopDesktopCaptureSafe();
  if (res.provider === "local_hybrid" && await readChiefOwner(res.session_id, res.thread_id)) await api.voiceLiveStop().catch(() => undefined);
  else detachedChief = true;
}

function applyLiveStreamEvent(
  event: LiveTalkerStreamEvent,
  set: (partial: Partial<LiveVoiceCallState> | ((s: LiveVoiceCallState) => Partial<LiveVoiceCallState> | LiveVoiceCallState)) => void,
  get: () => LiveVoiceCallState,
): void {
  if (event.type === "chief_handoff") {
    if (acceptsHandoff(get(), event)) set({ handoff: event });
  } else if (event.type === "status") {
    const live = event.status;
    const cur = get();
    if (cur.chiefChat && live.active && (live.session_id !== cur.sessionId ||
      live.thread_id !== cur.threadId || live.provider !== "local_hybrid")) {
      detachChief(set);
      return;
    }
    if (!live.active && !live.error && cur.active && cur.status !== "connecting" && cur.status !== "error") {
      resetEndedCall(set, { provider: live.provider, keyConfigured: live.key_configured, liveStatusLoaded: true, liveStatusError: null });
      return;
    }
    set((s) => ({
      provider: live.provider, keyConfigured: live.key_configured, liveStatusLoaded: true, liveStatusError: null,
      micMuted: live.active ? Boolean(live.muted) : s.micMuted,
      sessionId: live.active ? (live.session_id ?? s.sessionId) : s.sessionId,
      assistantCaption: !s.assistantCaption && live.last_announcement ? live.last_announcement : s.assistantCaption,
      status: live.error ? "error" : live.active && s.status === "connecting" ? "listening" : s.status,
      error: live.error ?? s.error,
      ...(live.error ? { handoff: null, turnNotice: null } : {}),
    }));
  } else if (event.type === "speaking") {
    set((s) => (s.active && s.status !== "error" ? { status: "speaking", turnNotice: null } : s));
  } else if (event.type === "listening") {
    set((s) => (s.active ? { status: "listening", error: null, turnNotice: null } : s));
  } else if (event.type === "user_transcript") {
    set((s) => (s.active ? { partialSpeech: !event.is_final, userCaption: event.text, status: !s.micMuted && s.status !== "error" ? (event.is_final ? "thinking" : "listening") : s.status } : s));
  } else if (event.type === "assistant_text") {
    set((s) => {
      if (!s.active) return s;
      const next = event.is_final ? event.text : assistantCaptionFinal ? event.text : `${s.assistantCaption}${event.text}`;
      assistantCaptionFinal = event.is_final;
      // Cloud transports keep their existing signal. Local captions can arrive
      // before synthesis or without an available audio output.
      const status = s.provider === "local_hybrid" || s.status === "error" ? s.status : "speaking";
      return { assistantCaption: next, status, ...(event.is_final ? { turnNotice: null } : {}) };
    });
  } else if (event.type === "turn_notice") {
    set((s) => {
      if (!s.active) return s;
      const msg = event.message.trim();
      const notice = msg ? { kind: event.kind, message: msg } : null;
      if (event.kind === "thinking") return { status: "thinking", error: null, turnNotice: null };
      if (event.kind === "waiting_for_more") return { status: "waiting_for_more", error: null };
      if (event.kind === "working_in_background") return { status: "working_in_background", turnNotice: notice, error: null };
      return { turnNotice: notice, error: null, status: s.status === "error" ? "listening" : s.status };
    });
  } else if (event.type === "barged_in" || event.type === "stopped_by_voice") {
    handoffPlayback.dispatchEvent(new Event("interrupt"));
    assistantCaptionFinal = true;
    set((s) => (s.active && s.status !== "error" ? { status: "listening", turnNotice: null } : s));
  } else if (event.type === "muted") {
    set((s) => (s.active ? { micMuted: event.muted, status: !event.muted && s.status === "idle" ? "listening" : s.status } : s));
  } else if (event.type === "error") {
    set((s) => (s.active ? { status: "error", handoff: null, error: event.message.trim() || "Live voice session error.", turnNotice: null } : s));
  } else if (event.type === "closed") {
    if (get().status === "error") { teardownLiveStream(); void stopDesktopCaptureSafe(); set({ sessionId: null }); }
    else resetEndedCall(set);
  }
}

function attachLiveStream(
  seq: number,
  set: (partial: Partial<LiveVoiceCallState> | ((s: LiveVoiceCallState) => Partial<LiveVoiceCallState> | LiveVoiceCallState)) => void,
  get: () => LiveVoiceCallState,
  attempt = 0,
): void {
  teardownLiveStream();
  if (typeof api.subscribeVoiceLiveStream !== "function") return;
  const controller = new AbortController();
  liveStreamAbort = controller;
  let disconnected = false;
  const current = () => seq === callSeq && liveStreamAbort === controller && !controller.signal.aborted;
  const reconnect = () => {
    if (!current() || disconnected) return;
    disconnected = true;
    const { sessionId, threadId } = get();
    set({ handoff: null, turnNotice: null });
    if (attempt >= 2 || get().status === "error") { detachChief(set); return; }
    const timer = setTimeout(async () => {
      if (!current()) return;
      const status = await readChiefOwner(sessionId, threadId);
      if (!current()) return;
      if (!status || status.error) { detachChief(set); return; }
      set({ micMuted: Boolean(status.muted) });
      attachLiveStream(seq, set, get, attempt + 1);
    }, 350 * 2 ** attempt);
    controller.signal.addEventListener("abort", () => clearTimeout(timer), { once: true });
  };
  stopLiveStreamFn = api.subscribeVoiceLiveStream(
    {
      onEvent: (event) => { if (current() && !disconnected) applyLiveStreamEvent(event, set, get); },
      onError: (failure) => {
        if (!current()) return;
        if (get().chiefChat) return reconnect();
        set((s) => (s.active ? { status: "error", error: errorText(failure), turnNotice: null } : s));
      },
      onClose: () => {
        if (!current()) return;
        if (get().chiefChat) return reconnect();
        liveStreamAbort = null;
        stopLiveStreamFn = null;
        void get().refreshLiveStatus().then((live) => {
          if (seq !== callSeq) return;
          const cur = get();
          if (!cur.active || cur.status === "error") return;
          if (!live || !live.active) {
            resetEndedCall(set, live?.error ? { active: true, status: "error", error: live.error } : undefined);
          }
        });
      },
    },
    controller.signal,
  );
}

export const useLiveVoiceCallStore = create<LiveVoiceCallState>((set, get) => ({
  ...baseState(readLiveVoicePrefs()),
  ...createVoicePicker(set, get),

  async refreshLiveStatus(expectedProvider) {
    if (get().status === "connecting" || pendingStart) return null;
    const seq = ++liveStatusSeq;
    if (pendingRelease) await pendingRelease;
    if (seq !== liveStatusSeq) return null;
    if (typeof api.voiceLiveStatus !== "function") {
      if (typeof api.voiceConfig === "function") {
        try {
          const cfg = await api.voiceConfig();
          if (seq === liveStatusSeq && cfg.live_provider && (!expectedProvider || cfg.live_provider === expectedProvider)) {
            set((s) => (s.active || (s.providerExplicit && !expectedProvider) ? s : { provider: cfg.live_provider, keyConfigured: cfg.live_provider === "local_hybrid" }));
          }
        } catch { /* ignore */ }
      }
      return null;
    }
    try {
      const live = await api.voiceLiveStatus();
      if (seq !== liveStatusSeq) return null;
      // A status response does not attest to the routing policy at session start.
      // Never attach an unidentified Local Hybrid session after a reload.
      const current = get();
      if (live.active && (live.provider === "local_hybrid" || current.chiefChat || expectsChiefChat()) &&
        (!current.active || !current.sessionId || current.sessionId !== live.session_id ||
          current.threadId !== live.thread_id || current.provider !== live.provider)) {
        if (current.active && current.chiefChat) detachChief(set);
        else if (!detachedChief) await current.stopCall();
        return null;
      }
      if (expectedProvider && live.provider !== expectedProvider) return null;
      set((s) => {
        if (!live.active && !expectedProvider && s.providerExplicit && live.provider !== s.provider) return s;
        return {
          provider: live.provider,
          providerExplicit: expectedProvider ? false : s.providerExplicit,
          keyConfigured: live.key_configured,
          liveStatusLoaded: true,
          liveStatusError: live.error ?? null,
          active: live.active || s.active,
          micMuted: live.active ? Boolean(live.muted) : s.micMuted,
          sessionId: live.active ? (live.session_id ?? s.sessionId) : s.active ? s.sessionId : null,
          threadId: live.active ? (live.thread_id ?? s.threadId) : s.threadId,
          status: live.error ? "error" : live.active ? (s.status === "idle" ? "listening" : s.status) : s.active ? s.status : "idle",
          assistantCaption: live.last_announcement ?? s.assistantCaption,
          error: live.error ?? (live.active ? null : s.error),
        };
      });
      return live;
    } catch (failure: unknown) {
      if (seq === liveStatusSeq) set({ liveStatusError: errorText(failure) });
      return null;
    }
  },

  async startCall(opts) {
    const seq = ++callSeq;
    liveStatusSeq += 1;
    muteSeq += 1;
    teardownLiveStream();
    const s = get();
    let chiefChat = expectsChiefChat();
    let explicitProvider: LiveTalkerProvider | undefined = chiefChat ? "local_hybrid" : opts?.provider ?? (s.providerExplicit ? s.provider : undefined);
    const threadId = opts?.threadId?.trim() || undefined;
    const locale = localeForLanguage(s.language);
    set({ announcing: false, partialSpeech: false, handoff: null, chiefChat, changingModel: false, missingChief: false, chiefModel: null, resumeChief: false, active: true, status: "connecting", sessionId: null, threadId: threadId ?? null, ...(explicitProvider ? { provider: explicitProvider } : {}), micMuted: false, turnNotice: null, error: null, startedAt: s.startedAt ?? Date.now(), userCaption: "", assistantCaption: "" });
    const voice = useVoiceStore.getState();
    if (voice.phase !== "idle" || voice.activeSessionId !== null || voice.paused || voice.error || voice.pillOpen) {
      await voice.closePill().catch(() => undefined);
    }
    if (seq !== callSeq) return false;
    if (typeof api.voiceLiveStart !== "function") {
      set({ active: true, status: "error", sessionId: null, error: "Live voice endpoint is unavailable." });
      return false;
    }
    let endStart: (() => void) | undefined;
    try {
      const desktopCapture = isDesktopLiveCaptureAvailable();
      const config = await api.voiceConfig();
      if (seq !== callSeq) return false;
      const route = config.routing_mode ?? "fast_companion";
      if (route === "chief_chat") {
        requireChiefChat(true);
        chiefChat = true;
        explicitProvider = "local_hybrid";
        set({ chiefChat, provider: explicitProvider });
      }
      if (seq !== callSeq) return false;
      if ((pendingStart || pendingRelease) && !await waitForPreviousCall()) {
        if (seq === callSeq) set({ status: "error", error: "The previous call is still closing. Try again shortly." });
        return false;
      }
      if (seq !== callSeq) return false;
      if (chiefChat) {
        const chiefModel = await readChiefBinding(config, threadId);
        if (seq !== callSeq) return false;
        set({ chiefModel });
      }
      pendingStart = new Promise<void>((resolve) => { endStart = resolve; });
      const res = await api.voiceLiveStart({ expected_routing_mode: route, ...(explicitProvider ? { provider: explicitProvider } : {}), ...(threadId ? { thread_id: threadId } : {}), ...(locale ? { locale } : {}), voice_name: s.voiceId, tts_rate: s.speed, ...(desktopCapture ? { external_audio: true } : {}) });
      if (seq !== callSeq) {
        if (res.active) await releaseLateStart(chiefChat, res);
        return false;
      }
      if (chiefChat && res.active && (!res.session_id || res.provider !== "local_hybrid" || res.thread_id !== threadId)) {
        detachChief(set);
        return false;
      }
      if (!res.active || res.error) {
        void stopDesktopCaptureSafe(res.active);
        set({ active: true, status: "error", sessionId: null, provider: res.provider, keyConfigured: res.key_configured, micMuted: false, error: res.error ?? "Live voice session could not be started." });
        return false;
      }
      const sessionId = res.session_id ?? "live-session";
      if (desktopCapture) {
        try {
          desktopCaptureActive = true;
          lastDesktopSpeaking = false;
          await startDesktopLiveCapture({ sessionId, provider: res.provider, engine: voice.voiceEngine ?? config.engine ?? null, locale: locale ?? res.locale ?? voice.voiceLocale ?? config.locale ?? null, turnEndSilenceMs: voice.turnEndSilenceMs ?? config.turn_end_silence_ms ?? null });
        } catch (captureErr: unknown) {
          if (seq !== callSeq) { await releaseLateStart(chiefChat, res); return false; }
          void stopDesktopCaptureSafe(true);
          set({ active: true, status: "error", sessionId: null, provider: res.provider, keyConfigured: res.key_configured, micMuted: false, error: errorText(captureErr) });
          return false;
        }
        if (seq !== callSeq) {
          await releaseLateStart(chiefChat, res);
          return false;
        }
      }
      set({
        active: true, status: "listening", sessionId,
        provider: res.provider, keyConfigured: res.key_configured, liveStatusLoaded: true, liveStatusError: null,
        micMuted: Boolean(res.muted), assistantCaption: res.last_announcement ?? "", turnNotice: null,
        error: null, startedAt: get().startedAt ?? Date.now(),
      });
      detachedChief = false;
      attachLiveStream(seq, set, get);
      return true;
    } catch (failure: unknown) {
      // Start can take effect even when its reply is lost. Register cleanup
      // before releasing the start barrier, including after a local hangup.
      if (endStart && !(chiefChat && seq !== callSeq)) void stopDesktopCaptureSafe(true);
      if (seq !== callSeq) return false;
      teardownLiveStream();
      set({ active: true, status: "error", sessionId: null, missingChief: failure instanceof MissingChiefChat, error: errorText(failure) });
      return false;
    } finally {
      if (endStart) { pendingStart = null; endStart(); }
    }
  },

  async holdChiefInput(threadId) {
    const current = get();
    if (!current.chiefChat || current.threadId !== threadId || !current.active) return async () => {};
    if (!current.sessionId) {
      await current.pauseChief();
      return async () => {};
    }
    const seq = callSeq;
    const restore = !current.micMuted;
    set({ changingModel: true });
    try {
      const result = await api.voiceLiveMute({ muted: true });
      if (!result.ok || !result.muted || seq !== callSeq) throw new Error("Couldn’t pause voice input.");
      if (desktopCaptureActive) await setDesktopLiveCaptureMuted(true);
      if (seq !== callSeq) throw new Error("Call changed while picking a model.");
      set({ micMuted: true });
    } catch (failure) {
      if (seq === callSeq) await get().pauseChief();
      throw failure;
    }
    return async model => {
      if (seq !== callSeq) return;
      if (!model) return get().pauseChief();
      set({ chiefModel: model, changingModel: false });
      if (restore && get().micMuted && !await get().toggleMute() && seq === callSeq) await get().pauseChief();
    };
  },

  async pauseChief() {
    if (!get().chiefChat || !get().active) return;
    const stopped = get().stopCall();
    set({ resumeChief: true });
    await stopped;
  },

  async stopCall() {
    const stopService = !(get().chiefChat && !get().sessionId) && !detachedChief;
    set({ chiefChat: false, changingModel: false, missingChief: false, chiefModel: null, resumeChief: false });
    callSeq += 1;
    liveStatusSeq += 1;
    muteSeq += 1;
    teardownLiveStream();
    stopPreviewPlayback();
    useLiveVoiceUiStore.getState().clearSession();
    const closeLegacy = useVoiceStore.getState().closePill().catch(() => undefined);
    clearLegacyVoiceArtifacts();
    const release = stopDesktopCaptureSafe(stopService);
    set({ announcing: false, partialSpeech: false, handoff: null, active: false, status: "idle", sessionId: null, threadId: null, micMuted: false, startedAt: null, userCaption: "", assistantCaption: "", turnNotice: null, error: null, pickerOpen: false, previewingVoiceId: null });
    await Promise.all([closeLegacy, release]);
  },

  async toggleMute() {
    const s = get();
    if (!s.active || s.changingModel) return false;
    const prevMuted = s.micMuted;
    const nextMuted = !prevMuted;
    const seq = callSeq;
    const mSeq = ++muteSeq;
    set({ micMuted: nextMuted, error: s.status === "error" ? s.error : null });
    if (typeof api.voiceLiveMute !== "function") {
      set({ micMuted: prevMuted, error: "Live mute endpoint is unavailable." });
      return false;
    }
    const desktopCapture = isDesktopLiveCaptureAvailable();
    if (desktopCapture) void setDesktopLiveCaptureMuted(nextMuted).catch(() => undefined);
    try {
      const res = await api.voiceLiveMute({ muted: nextMuted });
      if (seq !== callSeq || mSeq !== muteSeq) return false;
      if (desktopCapture && res.muted !== nextMuted) void setDesktopLiveCaptureMuted(res.muted).catch(() => undefined);
      set({ micMuted: res.muted });
      return true;
    } catch (failure: unknown) {
      if (seq !== callSeq || mSeq !== muteSeq) return false;
      if (desktopCapture) void setDesktopLiveCaptureMuted(prevMuted).catch(() => undefined);
      set({ micMuted: prevMuted, error: errorText(failure) });
      return false;
    }
  },

  async interrupt() {
    stopPreviewPlayback();
    const s = get();
    set((cur) => ({ previewingVoiceId: null, turnNotice: null, status: cur.active && !cur.micMuted && cur.status !== "error" ? "listening" : cur.status }));
    if (!s.active) {
      if (typeof api.voiceStopTts === "function") void api.voiceStopTts().catch(() => undefined);
      return true;
    }
    const seq = callSeq;
    if (typeof api.voiceLiveInterrupt !== "function") {
      set({ error: "Live interrupt endpoint is unavailable." });
      return false;
    }
    try {
      await api.voiceLiveInterrupt();
      if (seq !== callSeq) return false;
      assistantCaptionFinal = true;
      set((cur) => ({ status: cur.active && !cur.micMuted && cur.status !== "error" ? "listening" : cur.status }));
      return true;
    } catch (failure: unknown) {
      if (seq !== callSeq) return false;
      set({ error: errorText(failure) });
      return false;
    }
  },

  registerOverlayMount() {
    mountedOverlays += 1;
    const cur = get();
    if (cur.active && cur.status !== "connecting" && cur.status !== "error" && !liveStreamAbort) attachLiveStream(callSeq, set, get);
    return () => {
      mountedOverlays = Math.max(0, mountedOverlays - 1);
      if (mountedOverlays === 0) teardownLiveStream();
    };
  },

  hydrateProvider(provider) {
    set((s) => (s.active || s.providerExplicit || s.provider === provider ? s : { provider, keyConfigured: provider === "local_hybrid" }));
  },
  setProvider(provider) {
    liveStatusSeq += 1;
    set({ provider, providerExplicit: true, keyConfigured: provider === "local_hybrid" });
  },
  setPickerOpen(pickerOpen) { set({ pickerOpen }); },
  setStatus(status) { set({ status }); },
  setCaptions(patch) {
    set((s) => ({ userCaption: patch.user ?? s.userCaption, assistantCaption: patch.assistant ?? s.assistantCaption }));
  },

  reset() { detachedChief = false; callSeq += 1; liveStatusSeq += 1; muteSeq += 1; mountedOverlays = 0; teardownLiveStream(); if (desktopCaptureActive) void stopDesktopCaptureSafe(); stopPreviewPlayback(); set(baseState({})); },
}));

if (typeof window !== "undefined") {
  useLiveVoiceCallStore.subscribe((s) => syncDesktopSpeaking(s.active && !s.micMuted && (s.announcing || s.status === "speaking")));
  window.addEventListener("orbyn:live-voice-prefs", (e: Event) => {
    const d = (e as CustomEvent<StoredLiveVoicePrefs>).detail;
    if (d && typeof d === "object") useLiveVoiceCallStore.setState((s) => ({ voiceId: typeof d.voiceId === "string" && d.voiceId.trim() ? d.voiceId.trim() : s.voiceId, speed: typeof d.speed === "number" ? clampVoiceSpeed(d.speed) : s.speed, language: typeof d.language === "string" && VOICE_LANGUAGE_OPTIONS.some((o) => o.value === d.language) ? d.language : s.language }));
  });
}
