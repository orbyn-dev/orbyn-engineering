import { request } from "./transport.ts";

export type ProviderProtocol = "open_ai_responses" | "open_ai_chat_completions" | "anthropic_messages";
export type EndpointUrlMode = "base_url" | "full_route";
export type AuthMode = "none_local_trusted" | "bearer_key" | "anthropic_api_key";
export type VerificationState = "configured" | "reachable" | "text_verified" | "tools_verified" | "restricted";
export type CapabilitySupport = "unsupported" | "unverified" | "verified";

export interface CapabilitySnapshot {
  declared_tools: boolean;
  observed_tools: boolean | null;
  declared_streaming: boolean;
  observed_streaming: boolean | null;
  max_context_tokens: number | null;
  version: number;
}

export interface CustomEndpointCapabilities {
  streaming: CapabilitySupport;
  tools: CapabilitySupport;
  model_listing: CapabilitySupport;
}

export interface UpsertProfileSpec {
  profile_id: string;
  name: string;
  protocol: ProviderProtocol;
  url_mode: EndpointUrlMode;
  endpoint_url: string;
  auth_mode: AuthMode;
  credential_ref: string | null;
  model_id: string;
  explicit_local_trust: boolean;
  extra_headers?: Record<string, string>;
  max_context_tokens?: number | null;
}

export interface ManagedProviderProfile {
  profile_id: string;
  name: string;
  protocol: ProviderProtocol;
  url_mode: EndpointUrlMode;
  endpoint_url: string;
  normalized_route: string;
  is_local_loopback: boolean;
  explicit_local_trust: boolean;
  auth_mode: AuthMode;
  credential_ref: string | null;
  credential_revoked: boolean;
  model_id: string;
  allowed_models: string[];
  extra_headers: Record<string, string>;
  verification: VerificationState;
  capabilities: CapabilitySnapshot;
  endpoint_capabilities: CustomEndpointCapabilities;
  tools_permitted: boolean;
  revision: number;
}

export type EffectiveScope =
  | { kind: "global" }
  | { kind: "project"; project_id: string }
  | { kind: "scheduled_task"; project_id: string; schedule_id: string }
  | { kind: "crew_worker"; project_id: string; worker_preset: string };

export interface EffectiveModelSelection {
  source_scope: EffectiveScope;
  profile_id: string;
  profile_name: string;
  protocol: ProviderProtocol;
  normalized_route: string;
  model_id: string;
  revision: number;
  verification: VerificationState;
  tools_permitted: boolean;
  capabilities: CapabilitySnapshot;
}

export interface EffectiveHarnessModelResponse {
  scope: EffectiveScope;
  effective: EffectiveModelSelection | null;
}

export interface ProfileConnectionTestResult {
  profile: ManagedProviderProfile;
  status: string;
  error: string | null;
  final_request_url: string;
  models_probe_url: string | null;
  metered_tokens_sent: boolean;
  discovered_models: string[];
  manual_model_fallback: boolean;
  verification: VerificationState;
  capabilities: CapabilitySnapshot;
}

export interface HarnessScopeQuery {
  project_id?: string;
  schedule_id?: string;
  worker_preset?: string;
}

export interface SetEffectiveHarnessModelPayload extends HarnessScopeQuery {
  profile_id: string | null;
  model_override?: string | null;
}

const q = encodeURIComponent;

function buildScopeQuery(scope: HarnessScopeQuery): string {
  const params = new URLSearchParams();
  if (scope.project_id?.trim()) params.set("project_id", scope.project_id.trim());
  if (scope.schedule_id?.trim()) params.set("schedule_id", scope.schedule_id.trim());
  if (scope.worker_preset?.trim()) params.set("worker_preset", scope.worker_preset.trim());
  const encoded = params.toString();
  return encoded ? `?${encoded}` : "";
}

export const listHarnessProfiles = (signal?: AbortSignal) =>
  request<{ profiles: ManagedProviderProfile[] }>("GET", "/api/harness/profiles", undefined, signal);

export const upsertHarnessProfile = (spec: UpsertProfileSpec) =>
  request<ManagedProviderProfile>("POST", "/api/harness/profiles", spec);

export const deleteHarnessProfile = (id: string) =>
  request<void>("DELETE", `/api/harness/profiles/${q(id)}`);

export const revokeHarnessProfile = (id: string) =>
  request<ManagedProviderProfile>("POST", `/api/harness/profiles/${q(id)}/revoke`);

export const testHarnessProfile = (
  id: string,
  options: { allow_metered_text_probe?: boolean; cancel?: boolean } = {},
  signal?: AbortSignal,
) =>
  request<ProfileConnectionTestResult>(
    "POST",
    `/api/harness/profiles/${q(id)}/test`,
    { allow_metered_text_probe: Boolean(options.allow_metered_text_probe), ...(options.cancel ? { cancel: true } : {}) },
    signal,
  );

export const getEffectiveHarnessModel = (scope: HarnessScopeQuery = {}, signal?: AbortSignal) =>
  request<EffectiveHarnessModelResponse>("GET", `/api/harness/effective-model${buildScopeQuery(scope)}`, undefined, signal);

export const setEffectiveHarnessModel = (payload: SetEffectiveHarnessModelPayload) =>
  request<EffectiveHarnessModelResponse>("PUT", "/api/harness/effective-model", payload);

export const harnessEndpoints = {
  listHarnessProfiles,
  upsertHarnessProfile,
  deleteHarnessProfile,
  revokeHarnessProfile,
  testHarnessProfile,
  getEffectiveHarnessModel,
  setEffectiveHarnessModel,
};
