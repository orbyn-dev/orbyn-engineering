export { beginModelWrite, requireChiefChat } from "./state/chiefChat";
import { lazy } from "react";
export {
  DEFAULT_VOICE_HOTKEY,
  matchesVoiceHotkey,
} from "./api/voiceBridge";
export { validateVoiceHotkey } from "./api/voiceHotkey";
export {
  ComposerDictateButton,
  ComposerDictationBar,
  ComposerStartVoiceButton,
  DICTATION_HOLD_MS,
  dictateShortcutInfo,
  matchesDictateShortcut,
  type ComposerDictateButtonProps,
  type ComposerDictationBarProps,
  type ComposerStartVoiceButtonProps,
} from "./ui/composer/ComposerDictationControls";
export {
  ComposerVoiceButton,
  ComposerVoiceTray,
  type ComposerVoiceButtonProps,
  type ComposerVoiceTrayProps,
} from "./ui/composer/ComposerVoiceControls";
export const FloatingVoicePill = lazy(() =>
  import("./ui/FloatingVoicePill").then((module) => ({ default: module.FloatingVoicePill })),
);
export const LivePillCoordinator = lazy(() =>
  import("./ui/LivePillCoordinator").then((module) => ({ default: module.LivePillCoordinator })),
);
export type { LivePillCoordinatorProps } from "./ui/LivePillCoordinator";
export {
  LiveVoiceCallOverlay,
  type LiveVoiceCallOverlayProps,
} from "./ui/LiveVoiceCallOverlay";
export { LiveVoiceHeader, type LiveVoiceHeaderProps } from "./ui/LiveVoiceHeader";
export {
  VoicePickerContent,
  VoicePickerPopover,
  type VoicePickerContentProps,
  type VoicePickerPopoverProps,
} from "./ui/VoicePickerPopover";
export const VoiceRuntime = lazy(() =>
  import("./ui/VoiceRuntime").then((module) => ({ default: module.VoiceRuntime })),
);
export {
  useDictationStore,
  type DictationMode,
  type DictationState,
} from "./state/dictationStore";
export {
  CURATED_VOICE_PRESETS,
  VOICE_LANGUAGE_OPTIONS,
  VOICE_SPEED_MAX,
  VOICE_SPEED_MIN,
  VOICE_SPEED_STEP,
  botStateForLiveCall,
  clampVoiceSpeed,
  formatVoiceSpeed,
  languageLabelFor,
  localeForLanguage,
  useLiveVoiceCallStore,
  type LiveCallStatus,
  type LiveVoiceCallState,
  type VoiceLanguageOption,
} from "./state/liveVoiceCallStore";
export {
  useLiveVoiceUiStore,
  type LiveVoiceUiState,
} from "./state/liveVoiceUiStore";
export {
  botStateForVoicePhase,
  useVoiceStore,
  type TranscriptFinalCallback,
  type VoicePhase,
  type VoiceState,
} from "./state/voiceStore";

export { readSmartPrefs, saveSmartPrefs, watchSmartPrefs, resolveSmartChat, resolveSmartModel, type SmartPrefs } from "./state/smartDictationPrefs";
export { refineSpeech } from "./state/smartDictation";
export { supportsVoiceFeature } from "./state/voiceCapabilities";
export { useSmartDictation } from "./ui/composer/useSmartDictation";
