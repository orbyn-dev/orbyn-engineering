import type {
  AuthMode,
  EffectiveScope,
  EndpointUrlMode,
  ManagedProviderProfile,
  ProviderProtocol,
} from "../../../src/api/endpoints/harness.ts";
import { err, type MockResponse } from "../types.ts";

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function asNonEmptyString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

export function parseProtocol(value: unknown): ProviderProtocol | null {
  if (value === "open_ai_responses" || value === "open_ai_chat_completions" || value === "anthropic_messages") {
    return value;
  }
  return null;
}

export function parseUrlMode(value: unknown): EndpointUrlMode {
  return value === "full_route" ? "full_route" : "base_url";
}

export function parseAuthMode(value: unknown): AuthMode | null {
  if (value === "none_local_trusted" || value === "bearer_key" || value === "anthropic_api_key") {
    return value;
  }
  return null;
}

export function parseExtraHeaders(value: unknown): Record<string, string> {
  if (!isRecord(value)) return {};
  const out: Record<string, string> = {};
  for (const [key, entry] of Object.entries(value)) {
    const cleanKey = key.trim();
    if (cleanKey && typeof entry === "string") out[cleanKey] = entry;
  }
  return out;
}

export function parseAllowedModels(value: unknown, primaryModel: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  const add = (candidate: unknown) => {
    const clean = asNonEmptyString(candidate);
    if (clean && !seen.has(clean)) {
      seen.add(clean);
      out.push(clean);
    }
  };
  if (Array.isArray(value)) {
    for (const item of value) add(item);
  }
  add(primaryModel);
  return out;
}

export function isLoopbackUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    const host = parsed.hostname.toLowerCase();
    return host === "localhost" || host === "127.0.0.1" || host === "::1" || host === "[::1]";
  } catch {
    return false;
  }
}

export function validateEndpointUrl(rawUrl: string, explicitLocalTrust: boolean, authMode: AuthMode): string | null {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return "Enter a valid http:// or https:// endpoint URL.";
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return "Endpoint URL must use https:// (or http:// on local loopback).";
  }
  const loopback = isLoopbackUrl(rawUrl);
  if (parsed.protocol === "http:" && (!loopback || !explicitLocalTrust)) {
    return "Unencrypted http:// endpoints require a local loopback address with explicit local trust enabled.";
  }
  if (authMode === "none_local_trusted" && (!loopback || !explicitLocalTrust)) {
    return "Local no-key authentication is only allowed on loopback addresses with explicit local trust enabled.";
  }
  return null;
}

export function resolveEndpointUrls(
  protocol: ProviderProtocol,
  urlMode: EndpointUrlMode,
  endpointUrl: string,
): { normalizedRoute: string; modelsProbeUrl: string | null } {
  const parsed = new URL(endpointUrl.trim());
  const origin = parsed.origin;
  const search = parsed.search;
  const trimmedPath = parsed.pathname.replace(/\/+$/, "");

  if (urlMode === "full_route") {
    return { normalizedRoute: `${origin}${trimmedPath}${search}`, modelsProbeUrl: null };
  }

  const terminal =
    protocol === "anthropic_messages"
      ? "/messages"
      : protocol === "open_ai_responses"
        ? "/responses"
        : "/chat/completions";

  if (trimmedPath.endsWith(terminal)) {
    const prefix = trimmedPath.slice(0, -terminal.length);
    return {
      normalizedRoute: `${origin}${trimmedPath}${search}`,
      modelsProbeUrl: `${origin}${prefix}/models${search}`,
    };
  }

  if (trimmedPath === "/v1" || trimmedPath.endsWith("/v1") || /\/v\d+(?:beta\d*|alpha\d*)?(?:\/openai)?$/i.test(trimmedPath)) {
    return {
      normalizedRoute: `${origin}${trimmedPath}${terminal}${search}`,
      modelsProbeUrl: `${origin}${trimmedPath}/models${search}`,
    };
  }

  return {
    normalizedRoute: `${origin}${trimmedPath}/v1${terminal}${search}`,
    modelsProbeUrl: `${origin}${trimmedPath}/v1/models${search}`,
  };
}

export function normalizeRoute(protocol: ProviderProtocol, urlMode: EndpointUrlMode, endpointUrl: string): string {
  return resolveEndpointUrls(protocol, urlMode, endpointUrl).normalizedRoute;
}

export function modelsProbeUrlFor(
  protocol: ProviderProtocol,
  urlMode: EndpointUrlMode,
  endpointUrl: string,
): string | null {
  return resolveEndpointUrls(protocol, urlMode, endpointUrl).modelsProbeUrl;
}

export function discoverPresetModels(endpointUrl: string, protocol: ProviderProtocol, authMode: AuthMode): string[] {
  const lower = endpointUrl.toLowerCase();
  if (lower.includes("anthropic.com")) {
    return ["claude-opus-4-6", "claude-sonnet-4-6", "claude-haiku-4-5-20251001"];
  }
  if (lower.includes("openai.com")) {
    return ["gpt-5.2", "gpt-5-mini", "o4-mini", "gpt-4.1"];
  }
  if (lower.includes("deepseek.com")) {
    return ["deepseek-chat", "deepseek-reasoner"];
  }
  if (lower.includes("generativelanguage.googleapis.com") || lower.includes("gemini")) {
    return ["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.5-flash-lite"];
  }
  if (lower.includes("openrouter.ai")) {
    return ["anthropic/claude-sonnet-4.6", "openai/gpt-5.2", "deepseek/deepseek-r1", "google/gemini-2.5-pro"];
  }
  if (lower.includes("11434") || lower.includes("ollama") || authMode === "none_local_trusted" || isLoopbackUrl(endpointUrl)) {
    return ["qwen2.5-coder:14b", "llama3.3:70b", "deepseek-r1:14b", "codestral:22b"];
  }
  if (protocol === "anthropic_messages") {
    return ["claude-sonnet-4-6", "claude-opus-4-6"];
  }
  return ["custom-coder-large", "custom-chat-fast"];
}

export function resolveScopeFromParams(params: {
  project_id?: string | null;
  schedule_id?: string | null;
  worker_preset?: string | null;
}): { ok: true; scope: EffectiveScope } | { ok: false; response: MockResponse } {
  const projectId = asNonEmptyString(params.project_id);
  const scheduleId = asNonEmptyString(params.schedule_id);
  const workerPreset = asNonEmptyString(params.worker_preset);
  if (scheduleId && workerPreset) {
    return { ok: false, response: err(400, "invalid_input", "Specify either schedule_id or worker_preset, not both.") };
  }
  if (scheduleId && !projectId) {
    return { ok: false, response: err(400, "invalid_input", "schedule_id requires project_id.") };
  }
  if (workerPreset && !projectId) {
    return { ok: false, response: err(400, "invalid_input", "worker_preset requires project_id.") };
  }
  if (projectId && scheduleId) return { ok: true, scope: { kind: "scheduled_task", project_id: projectId, schedule_id: scheduleId } };
  if (projectId && workerPreset) return { ok: true, scope: { kind: "crew_worker", project_id: projectId, worker_preset: workerPreset } };
  if (projectId) return { ok: true, scope: { kind: "project", project_id: projectId } };
  return { ok: true, scope: { kind: "global" } };
}

export function scopeKey(scope: EffectiveScope): string {
  switch (scope.kind) {
    case "global": return "global";
    case "project": return `project:${scope.project_id}`;
    case "scheduled_task": return `schedule:${scope.project_id}:${scope.schedule_id}`;
    case "crew_worker": return `crew_worker:${scope.project_id}:${scope.worker_preset}`;
  }
}

export function inheritanceChain(scope: EffectiveScope): EffectiveScope[] {
  switch (scope.kind) {
    case "global": return [scope];
    case "project": return [scope, { kind: "global" }];
    case "scheduled_task":
    case "crew_worker":
      return [scope, { kind: "project", project_id: scope.project_id }, { kind: "global" }];
  }
}

export function isProfileUsable(profile: ManagedProviderProfile): boolean {
  if (profile.credential_revoked || profile.verification === "restricted") return false;
  if (profile.auth_mode === "none_local_trusted") return true;
  return profile.has_credential === true;
}
