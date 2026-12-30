import { harnessModelProof } from "../../../product/engines/harnessModel";
import { ApiFailure, NETWORK_ERROR } from "../../../api/client";
import type {
  AuthMode,
  EndpointUrlMode,
  ManagedProviderProfile,
  ProviderProtocol,
  VerificationState,
} from "../../../api/endpoints/harness";
import { resolveProviderBrand, type ProviderBrand } from "../../../product/ui/ProviderLogo";
import type { StatusPillTone } from "../../../ui/native";

export type HarnessPresetId =
  | "anthropic"
  | "openai"
  | "deepseek"
  | "gemini"
  | "openrouter"
  | "ollama"
  | "custom";

export interface HarnessPreset {
  id: HarnessPresetId;
  brand: ProviderBrand;
  title: string;
  subtitle: string;
  defaultName: string;
  protocol: ProviderProtocol;
  url_mode: EndpointUrlMode;
  endpoint_url: string;
  auth_mode: AuthMode;
  defaultModelId: string;
  explicit_local_trust: boolean;
  apiKeyPlaceholder: string;
}

/**
 * First-party & local quick-connect presets for Orbyn Harness.
 * Never emit slash-less `credential_ref` strings: leave `credential_ref` blank by default so the
 * backend stores write-only API keys under `harness:{profile_id}/API_KEY` automatically.
 */
export const HARNESS_PRESETS: readonly HarnessPreset[] = [
  {
    id: "anthropic",
    brand: "claude",
    title: "Anthropic",
    subtitle: "Claude Opus, Sonnet & Haiku",
    defaultName: "Anthropic",
    protocol: "anthropic_messages",
    url_mode: "base_url",
    endpoint_url: "https://api.anthropic.com",
    auth_mode: "anthropic_api_key",
    defaultModelId: "claude-sonnet-4-6",
    explicit_local_trust: false,
    apiKeyPlaceholder: "sk-ant-...",
  },
  {
    id: "openai",
    brand: "codex",
    title: "OpenAI",
    subtitle: "GPT-5 & o-series via Responses",
    defaultName: "OpenAI",
    protocol: "open_ai_responses",
    url_mode: "base_url",
    endpoint_url: "https://api.openai.com/v1",
    auth_mode: "bearer_key",
    defaultModelId: "gpt-5.2",
    explicit_local_trust: false,
    apiKeyPlaceholder: "sk-...",
  },
  {
    id: "deepseek",
    brand: "deepseek",
    title: "DeepSeek",
    subtitle: "DeepSeek Flash & V4 Pro",
    defaultName: "DeepSeek",
    protocol: "open_ai_chat_completions",
    url_mode: "base_url",
    endpoint_url: "https://api.deepseek.com",
    auth_mode: "bearer_key",
    defaultModelId: "deepseek-flash",
    explicit_local_trust: false,
    apiKeyPlaceholder: "sk-...",
  },
  {
    id: "gemini",
    brand: "gemini",
    title: "Google Gemini",
    subtitle: "Gemini 2.5 via OpenAI API",
    defaultName: "Google Gemini",
    protocol: "open_ai_chat_completions",
    url_mode: "base_url",
    endpoint_url: "https://generativelanguage.googleapis.com/v1beta/openai",
    auth_mode: "bearer_key",
    defaultModelId: "gemini-2.5-pro",
    explicit_local_trust: false,
    apiKeyPlaceholder: "AIza...",
  },
  {
    id: "openrouter",
    brand: "openrouter",
    title: "OpenRouter",
    subtitle: "Hosted models with one API key",
    defaultName: "OpenRouter",
    protocol: "open_ai_chat_completions",
    url_mode: "base_url",
    endpoint_url: "https://openrouter.ai/api/v1",
    auth_mode: "bearer_key",
    defaultModelId: "anthropic/claude-sonnet-4.6",
    explicit_local_trust: false,
    apiKeyPlaceholder: "sk-or-...",
  },
  {
    id: "ollama",
    brand: "ollama",
    title: "Ollama / Local",
    subtitle: "Local loopback · no API key",
    defaultName: "Ollama Local",
    protocol: "open_ai_chat_completions",
    url_mode: "base_url",
    endpoint_url: "http://127.0.0.1:11434/v1",
    auth_mode: "none_local_trusted",
    defaultModelId: "qwen2.5-coder:14b",
    explicit_local_trust: true,
    apiKeyPlaceholder: "",
  },
  {
    id: "custom",
    brand: "custom",
    title: "Custom Endpoint",
    subtitle: "Any OpenAI or Anthropic gateway",
    defaultName: "",
    protocol: "open_ai_chat_completions",
    url_mode: "base_url",
    endpoint_url: "",
    auth_mode: "bearer_key",
    defaultModelId: "",
    explicit_local_trust: false,
    apiKeyPlaceholder: "API key",
  },
];

export const PROTOCOL_LABELS: Record<ProviderProtocol, string> = {
  open_ai_responses: "OpenAI Responses",
  open_ai_chat_completions: "OpenAI Chat Completions",
  anthropic_messages: "Anthropic Messages",
};

export const URL_MODE_LABELS: Record<EndpointUrlMode, string> = {
  base_url: "Base URL",
  full_route: "Full route URL",
};

export const AUTH_MODE_LABELS: Record<AuthMode, string> = {
  bearer_key: "Bearer API key",
  anthropic_api_key: "Anthropic API key (x-api-key)",
  none_local_trusted: "Local loopback (no key)",
};

export const VERIFICATION_STATUS: Record<VerificationState, { label: string; tone: StatusPillTone }> = {
  configured: { label: "Not tested", tone: "idle" },
  reachable: { label: "Reachable", tone: "preview" },
  text_verified: { label: "Text only", tone: "waiting" },
  tools_verified: { label: "Tools verified", tone: "done" },
  restricted: { label: "Restricted", tone: "failed" },
};

/** Resolves an official ProviderLogo brand from endpoint URL, profile ID, or display name. */
export function resolveHarnessProfileBrand(
  profile: Pick<ManagedProviderProfile, "profile_id" | "name" | "endpoint_url" | "protocol" | "is_local_loopback">,
): ProviderBrand {
  const url = profile.endpoint_url.toLowerCase();
  if (url.includes("anthropic.com")) return "claude";
  if (url.includes("openai.com")) return "codex";
  if (url.includes("deepseek.com")) return "deepseek";
  if (url.includes("generativelanguage.googleapis.com") || url.includes("gemini")) return "gemini";
  if (url.includes("openrouter.ai")) return "openrouter";
  if (url.includes("11434") || url.includes("ollama")) return "ollama";
  const byName = resolveProviderBrand({ id: profile.profile_id, name: profile.name });
  if (byName !== "custom") return byName;
  if (profile.is_local_loopback) return "ollama";
  if (profile.protocol === "anthropic_messages") return "claude";
  return "custom";
}

/** True when a profile can actually serve model calls (local loopback or saved, unrevoked key). */
export function isProfileUsable(profile: ManagedProviderProfile): boolean {
  if (profile.credential_revoked || profile.verification === "restricted") return false;
  if (profile.auth_mode === "none_local_trusted") return true;
  return profile.has_credential === true;
}

/** Deduplicated list of enabled model IDs for a profile, starting with its default model_id. */
export function getProfileModels(profile: ManagedProviderProfile): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  const add = (candidate: string) => {
    const clean = candidate.trim();
    if (clean && !seen.has(clean)) {
      seen.add(clean);
      out.push(clean);
    }
  };
  add(profile.model_id);
  for (const model of profile.allowed_models) add(model);
  return out;
}

export const MAX_PROFILE_ID_LEN = 64;

export function slugifyProfileId(name: string, maxLen = MAX_PROFILE_ID_LEN): string {
  const raw = name.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
  return raw.slice(0, maxLen).replace(/-+$/g, "") || "custom-provider";
}

export function uniqueProfileId(name: string, existingIds: readonly string[]): string {
  const base = slugifyProfileId(name, MAX_PROFILE_ID_LEN);
  const used = new Set(existingIds);
  if (!used.has(base)) return base;
  let suffix = 2;
  for (;;) {
    const tag = `-${suffix}`;
    const prefix = base.slice(0, MAX_PROFILE_ID_LEN - tag.length).replace(/-+$/g, "") || "p";
    const candidate = `${prefix}${tag}`;
    if (!used.has(candidate)) return candidate;
    suffix += 1;
  }
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary);
}

function secretForms(secret: string): string[] {
  const out = new Set<string>([secret, encodeURIComponent(secret), JSON.stringify(secret).slice(1, -1)]);
  const addB64 = (b64: string) => { out.add(b64); out.add(b64.replace(/=+$/, "")); };
  try { addB64(btoa(secret)); } catch { /* non-Latin-1 */ }
  try { addB64(encodeBase64(new TextEncoder().encode(secret))); } catch { /* unavailable */ }
  return [...out].filter((form) => form !== "").sort((a, b) => b.length - a.length);
}

export function scrubHarnessSecret(text: string, secret?: string): string {
  if (!secret) return text;
  let clean = text;
  for (const form of secretForms(secret)) clean = clean.split(form).join("[removed]");
  return clean;
}

export function formatHarnessError(error: unknown, submittedSecret?: string): string {
  if (error instanceof DOMException && error.name === "AbortError") return "Probe cancelled.";
  if (error instanceof ApiFailure) {
    if (error.code === NETWORK_ERROR || error.status === 0) {
      return "You appear to be offline or the Orbyn service is unreachable.";
    }
    if (error.code === "local_credential_cleanup") {
      return "The profile change was saved. An old API key may remain in auth.json. Review the refreshed provider list.";
    }
    if (error.code === "local_credential_sync") {
      return "The profile was not changed. Orbyn couldn’t confirm the new key was saved to disk. Check the data folder and retry.";
    }
    if (error.code === "local_credential_store") {
      return "Orbyn couldn’t access auth.json. Check file permissions and retry.";
    }
    if (error.code === "keychain_access_denied") {
      return "macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access.";
    }
    if (error.code === "keychain_blocked") {
      return "The OS keychain is locked or refused access. Unlock it, then try again.";
    }
    const cleanMessage = scrubHarnessSecret(error.message, submittedSecret);
    if (error.status === 409 && error.code === "duplicate_name") {
      return cleanMessage || "A provider with that name already exists.";
    }
    if (error.status === 409 && error.code === "rebind_required") {
      return cleanMessage || "This endpoint changed; existing sessions require an explicit rebind.";
    }
    if (error.status === 403 && (error.code === "person_required" || error.code === "desktop_required")) {
      return "Desktop approval is required to modify Orbyn Harness providers.";
    }
    if (error.status === 403 && error.code === "credential_revoked") {
      return cleanMessage || "This provider's API key has been revoked.";
    }
    if (error.status === 400) return cleanMessage || "Check the endpoint URL, API key, or model ID and try again.";
    return cleanMessage || `Request failed (${error.status}).`;
  }
  const cleanMessage = error instanceof Error && error.message ? scrubHarnessSecret(error.message, submittedSecret) : "";
  return cleanMessage || "Something went wrong while updating Orbyn Harness.";
}

export function modelProof(profile: ManagedProviderProfile, model: string) {
  const proof = harnessModelProof(profile, model);
  return { ...proof, verification: VERIFICATION_STATUS[proof.verification] };
}
