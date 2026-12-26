import { vi } from "vitest";
import { api } from "../../../../api/client";
import type { ManagedProviderProfile } from "../../../../api/endpoints/harness";
import { useVoiceStore } from "../../state/voiceStore";
import { saveSmartPrefs } from "../../state/smartDictationPrefs";

export const profile: ManagedProviderProfile = {
  profile_id: "local", name: "Editor", protocol: "open_ai_chat_completions",
  endpoint_url: "http://localhost", normalized_route: "http://localhost/v1/chat/completions",
  url_mode: "base_url", auth_mode: "none_local_trusted", is_local_loopback: true, explicit_local_trust: true,
  credential_ref: null, credential_revoked: false, has_credential: false,
  model_id: "editor", allowed_models: ["editor"], extra_headers: {}, verification: "text_verified",
  capabilities: {
    declared_tools: false, observed_tools: null, declared_streaming: true,
    observed_streaming: true, max_context_tokens: null, version: 1,
  },
  endpoint_capabilities: { streaming: "verified", tools: "unsupported", model_listing: "unsupported" },
  tools_permitted: false, revision: 2,
};

export function mockSmartCapability() {
  useVoiceStore.setState({ voiceEnabled: true });
  vi.spyOn(api, "voiceStatus").mockResolvedValue({
    ready: false, engine: "os_native", listening: false, model_installed: false,
    capabilities: ["smart_dictation"],
  });
}

export function mockSmartDraft(projectId: string) {
  mockSmartCapability();
  saveSmartPrefs(projectId, {
    enabled: true, level: "balanced", glossary: [], consent: null,
    model: { profileId: "local", modelId: "editor" },
  });
  vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [profile] });
  return vi.spyOn(api, "voiceRefine").mockResolvedValue({ outcome: "refined", text: "Check login.", elapsed_ms: 1 });
}
