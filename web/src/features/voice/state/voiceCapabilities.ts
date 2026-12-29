import type { VoiceStatus } from "../../../api/types";

// Only a service snapshot can advertise optional behavior. Local capture
// readiness and a saved preference cannot establish server compatibility.
export function supportsVoiceFeature(
  status: VoiceStatus | null | undefined,
  feature: "smart_dictation" | "chief_chat" | "tts_replies",
): boolean {
  return Array.isArray(status?.capabilities) && status.capabilities.includes(feature);
}
