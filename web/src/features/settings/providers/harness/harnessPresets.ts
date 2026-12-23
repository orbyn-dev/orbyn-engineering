import { ApiFailure, NETWORK_ERROR } from "../../../../api/client";
import type {
  AuthMode,
  CapabilitySupport,
  EffectiveScope,
  EndpointUrlMode,
  ManagedProviderProfile,
  ProviderProtocol,
  VerificationState,
} from "../../../../api/endpoints/harness";
import type { StatusPillTone } from "../../../../ui/native";

export interface HarnessPreset {
  id: string;
  label: string;
  name: string;
  protocol: ProviderProtocol;
  url_mode: EndpointUrlMode;
  endpoint_url: string;
  auth_mode: AuthMode;
  credential_ref: string;
  model_id: string;
  explicit_local_trust: boolean;
}

export const HARNESS_PRESETS: readonly HarnessPreset[] = [
  { id: "openai-responses", label: "OpenAI Responses", name: "OpenAI Responses", protocol: "open_ai_responses", url_mode: "base_url", endpoint_url: "https://api.openai.com/v1", auth_mode: "bearer_key", credential_ref: "openai-api-key", model_id: "gpt-4.1", explicit_local_trust: false },
  { id: "openai-chat", label: "OpenAI Chat", name: "OpenAI Chat", protocol: "open_ai_chat_completions", url_mode: "base_url", endpoint_url: "https://api.openai.com/v1", auth_mode: "bearer_key", credential_ref: "openai-api-key", model_id: "gpt-4.1", explicit_local_trust: false },
  { id: "anthropic-messages", label: "Anthropic Messages", name: "Anthropic Messages", protocol: "anthropic_messages", url_mode: "base_url", endpoint_url: "https://api.anthropic.com", auth_mode: "anthropic_api_key", credential_ref: "anthropic-api-key", model_id: "claude-sonnet-4-20250514", explicit_local_trust: false },
  { id: "deepseek-chat", label: "DeepSeek Chat", name: "DeepSeek Chat", protocol: "open_ai_chat_completions", url_mode: "base_url", endpoint_url: "https://api.deepseek.com/v1", auth_mode: "bearer_key", credential_ref: "deepseek-api-key", model_id: "deepseek-chat", explicit_local_trust: false },
  { id: "deepseek-messages", label: "DeepSeek Messages", name: "DeepSeek Messages", protocol: "anthropic_messages", url_mode: "base_url", endpoint_url: "https://api.deepseek.com/anthropic", auth_mode: "anthropic_api_key", credential_ref: "deepseek-api-key", model_id: "deepseek-chat", explicit_local_trust: false },
  { id: "local-loopback", label: "Local Loopback", name: "Local Loopback", protocol: "open_ai_chat_completions", url_mode: "base_url", endpoint_url: "http://127.0.0.1:11434/v1", auth_mode: "none_local_trusted", credential_ref: "", model_id: "qwen2.5-coder:7b", explicit_local_trust: true },
  { id: "custom", label: "Custom", name: "", protocol: "open_ai_chat_completions", url_mode: "base_url", endpoint_url: "", auth_mode: "bearer_key", credential_ref: "", model_id: "", explicit_local_trust: false },
];

export const PROTOCOL_LABELS: Record<ProviderProtocol, string> = {
  open_ai_responses: "OpenAI Responses",
  open_ai_chat_completions: "OpenAI Chat",
  anthropic_messages: "Anthropic Messages",
};

export const AUTH_MODE_LABELS: Record<AuthMode, string> = {
  none_local_trusted: "Local no-key",
  bearer_key: "Bearer key",
  anthropic_api_key: "Anthropic API key",
};

export const URL_MODE_LABELS: Record<EndpointUrlMode, string> = {
  base_url: "Base URL",
  full_route: "Full route",
};

export const VERIFICATION_BADGES: Record<VerificationState, { label: string; tone: StatusPillTone }> = {
  configured: { label: "Configured", tone: "idle" },
  reachable: { label: "Reachable", tone: "preview" },
  text_verified: { label: "Text verified", tone: "waiting" },
  tools_verified: { label: "Tools verified", tone: "done" },
  restricted: { label: "Restricted", tone: "failed" },
};

export const CAPABILITY_LABELS: Record<CapabilitySupport, string> = {
  verified: "Verified",
  unverified: "Not verified",
  unsupported: "Unsupported",
};

export function formatEffectiveScope(scope: EffectiveScope): string {
  switch (scope.kind) {
    case "global": return "Global default";
    case "project": return `Project (${scope.project_id})`;
    case "scheduled_task": return `Scheduled task (${scope.project_id} / ${scope.schedule_id})`;
    case "crew_worker": return `Crew worker (${scope.project_id} / ${scope.worker_preset})`;
  }
}

export function slugifyProfileId(name: string): string {
  return name.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "custom-profile";
}

export function uniqueProfileId(name: string, existingIds: readonly string[]): string {
  const base = slugifyProfileId(name);
  const used = new Set(existingIds);
  if (!used.has(base)) return base;
  let suffix = 2;
  while (used.has(`${base}-${suffix}`)) suffix += 1;
  return `${base}-${suffix}`;
}

export function matchesHarnessProfile(profile: ManagedProviderProfile, needle: string): boolean {
  const query = needle.trim().toLowerCase();
  if (!query) return true;
  const hay = [
    profile.name,
    profile.profile_id,
    profile.model_id,
    profile.endpoint_url,
    profile.normalized_route,
    PROTOCOL_LABELS[profile.protocol],
    profile.credential_ref ?? "",
    ...profile.allowed_models,
  ].join(" ").toLowerCase();
  return hay.includes(query);
}

export function formatHarnessError(error: unknown): string {
  if (error instanceof DOMException && error.name === "AbortError") return "Connection probe stopped.";
  if (error instanceof ApiFailure) {
    if (error.code === NETWORK_ERROR || error.status === 0 || error.status === 503) {
      return "You appear to be offline or the Orbyn service is unreachable.";
    }
    if (error.status === 409 && error.code === "duplicate_name") {
      return error.message || "A connection profile with that name already exists.";
    }
    if (error.status === 409 && error.code === "rebind_required") {
      return error.message || "This endpoint changed; existing sessions require an explicit rebind.";
    }
    if (error.status === 403 && (error.code === "person_required" || error.code === "desktop_required")) {
      return "Access denied: desktop person approval is required to modify harness connections.";
    }
    if (error.status === 403 && error.code === "credential_revoked") {
      return error.message || "Access denied: this credential has been revoked.";
    }
    if (error.status === 403) return error.message || "Access denied for this harness connection action.";
    if (error.status === 400) return error.message || "Invalid endpoint, credential reference, or model ID.";
    return error.message || `Request failed (${error.status}).`;
  }
  return error instanceof Error && error.message ? error.message : "Something went wrong while updating harness connections.";
}
