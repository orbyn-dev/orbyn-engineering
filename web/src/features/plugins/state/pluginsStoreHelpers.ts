import type {
  AppConsentGrant,
  ComputerMode,
  ComputerUseConfig,
  JsonValue,
  PluginDescriptor,
  PluginsOverview,
  VoiceConfig,
  VoiceEngineKind,
} from "../../../api/types";

import { isRecord } from "../../../lib/storage";

export const COMPUTER_USE_ID = "computer_use";
export const SNAP_SHOT_ID = "snap_shot";
export const STREAMING_VOICE_ID = "streaming_voice";

export function normalizeComputerConfig(next: ComputerUseConfig): ComputerUseConfig {
  if (!next.enabled) return { ...next, mode: "off" };
  return next.mode === "off" ? { ...next, mode: "guide_only" } : next;
}

export function applyComputerOptimistic(
  current: ComputerUseConfig,
  enabled: boolean,
  config?: JsonValue,
): ComputerUseConfig {
  const next: ComputerUseConfig = { ...current, enabled };
  if (isRecord(config)) {
    if (config.mode === "off" || config.mode === "guide_only" || config.mode === "controlled") {
      next.mode = config.mode as ComputerMode;
    }
    if (typeof config.pointer_pause === "boolean") next.pointer_pause = config.pointer_pause;
    if (typeof config.double_esc_abort === "boolean") next.double_esc_abort = config.double_esc_abort;
  }
  return normalizeComputerConfig(next);
}

export function applyVoiceOptimistic(
  current: VoiceConfig,
  enabled: boolean,
  config?: JsonValue,
): VoiceConfig {
  const next: VoiceConfig = { ...current, enabled };
  if (isRecord(config)) {
    if (config.engine === "builtin_sherpa" || config.engine === "os_native") {
      next.engine = config.engine as VoiceEngineKind;
    }
    if (typeof config.hotkey === "string" && config.hotkey.trim()) next.hotkey = config.hotkey.trim();
    if (typeof config.floating_pill === "boolean") next.floating_pill = config.floating_pill;
    if (typeof config.tts_replies === "boolean") next.tts_replies = config.tts_replies;
    if (typeof config.include_active_window_default === "boolean") {
      next.include_active_window_default = config.include_active_window_default;
    }
    if (config.mode === "dictation" || config.mode === "push_to_talk" || config.mode === "continuous") {
      next.mode = config.mode;
    }
    if (
      config.live_provider === "local_hybrid" ||
      config.live_provider === "gemini_live" ||
      config.live_provider === "openai_realtime"
    ) {
      next.live_provider = config.live_provider;
    }
    if (config.routing_mode === "fast_companion" || config.routing_mode === "direct_thread") {
      next.routing_mode = config.routing_mode;
    }
    if (typeof config.fast_talker_model === "string") {
      const trimmed = config.fast_talker_model.trim();
      if (trimmed) next.fast_talker_model = trimmed;
      else delete next.fast_talker_model;
    }
  }
  return next;
}

export function sortGrants(grants: AppConsentGrant[]): AppConsentGrant[] {
  return [...grants].sort(
    (a, b) =>
      a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" }) ||
      a.app_id.localeCompare(b.app_id),
  );
}

export function updatePluginList(
  plugins: PluginDescriptor[],
  id: string,
  patch: Partial<PluginDescriptor> | PluginDescriptor,
): PluginDescriptor[] {
  return plugins.map((plugin) => (plugin.id === id ? { ...plugin, ...patch } : plugin));
}

export function clearSaving(savingIds: Record<string, boolean>, key: string): Record<string, boolean> {
  const next = { ...savingIds };
  delete next[key];
  return next;
}

export function reconcileOverview(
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
