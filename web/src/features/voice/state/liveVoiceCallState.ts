import type { LiveTalkerProvider, LiveTalkerStatus, LiveTalkerStreamEvent, VoiceTurnNoticeKind } from "../../../api/types";
import { CURATED_VOICE_PRESETS } from "../../../product/voice/voiceCatalog";
import type { BotState } from "../../crew";
import type { StoredLiveVoicePrefs } from "./liveVoiceCallPrefs";
import type { VoicePickerState } from "./liveVoicePicker";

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

export interface LiveVoiceCallState extends VoicePickerState {
  chiefChat: boolean;
  missingChief: boolean;
  chiefModel: string | null;
  chiefTools: boolean;
  resumeChief: boolean;
  pauseChief(): Promise<void>;
  changingModel: boolean;
  holdChiefInput(threadId: string): Promise<(saved: boolean) => Promise<void>>;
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

export const baseState = (stored: StoredLiveVoicePrefs) => ({
  announcing: false, partialSpeech: false, handoff: null, chiefChat: false, changingModel: false, missingChief: false, chiefTools: false, chiefModel: null as string | null, resumeChief: false,
  active: false, status: "idle" as LiveCallStatus, sessionId: null as string | null, threadId: null as string | null,
  provider: "local_hybrid" as LiveTalkerProvider, providerExplicit: false, keyConfigured: false,
  liveStatusLoaded: false, liveStatusError: null as string | null, micMuted: false, startedAt: null as number | null,
  voiceId: stored.voiceId ?? "sage", speed: stored.speed ?? 1.0, language: stored.language ?? "auto",
  userCaption: "", assistantCaption: "", turnNotice: null as LiveCallTurnNotice | null, error: null as string | null,
  pickerOpen: false, catalog: [...CURATED_VOICE_PRESETS], catalogLoaded: false, previewingVoiceId: null as string | null,
});
