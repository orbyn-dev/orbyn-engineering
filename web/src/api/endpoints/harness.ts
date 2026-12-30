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

export interface HarnessModelDetails {
  id: string;
  name?: string;
  context_window?: number;
  max_input_tokens?: number;
  max_output_tokens?: number;
  input_modalities?: string[];
  output_modalities?: string[];
  effort_levels?: string[];
  default_effort?: string;
  supports_tools?: boolean;
  supports_parallel_tools?: boolean;
  supports_streaming?: boolean;
  supports_structured_output?: boolean;
  supports_thinking?: boolean;
  supports_adaptive_thinking?: boolean;
  supports_disabled_thinking?: boolean;
  supports_manual_thinking?: boolean;
  messages_system_prompt_update?: string;
  messages_tool_update?: string;
}

export interface HarnessModelSettings {
  detected?: HarnessModelDetails;
  overrides?: HarnessModelDetails;
  preferred_effort?: string;
}

export interface UpsertProfileSpec {
  expected_revision?: number;
  profile_id: string;
  name: string;
  protocol: ProviderProtocol;
  url_mode: EndpointUrlMode;
  endpoint_url: string;
  auth_mode: AuthMode;
  credential_ref?: string | null;
  /** Write-only API key managed by the service. Never echoed back. */
  api_key?: string;
  model_id: string;
  model_settings?: Record<string, HarnessModelSettings>;
  clear_context_limit?: boolean;
  allowed_models?: string[];
  explicit_local_trust: boolean;
  extra_headers?: Record<string, string>;
  max_context_tokens?: number | null;
}

export interface ModelEvidence {
  verification: VerificationState;
  capabilities: CapabilitySnapshot;
  revision: number;
  tested_at_ms: number;
}

/** In-memory identity of a reviewed capture. Never retain an endpoint or credential. */
export type HarnessDestination = Readonly<{
  profile_id: string;
  model_id: string;
  revision: number;
  probe_generation: string;
}>;

export interface ManagedProviderProfile {
  probe_generation?: string;
  model_evidence?: Record<string, ModelEvidence>;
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
  credential_status?: "available" | "missing" | "legacy" | "binding_mismatch" | "revoked" | "unavailable" | "damaged";
  legacy_key_possible?: boolean;
  /** Compatibility flag for clients that only check availability. */
  has_credential?: boolean;
  model_id: string;
  model_settings?: Record<string, HarnessModelSettings>;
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
  model_id: string;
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

export interface DiscoverHarnessModelsPayload {
  protocol: ProviderProtocol;
  url_mode: EndpointUrlMode;
  endpoint_url: string;
  auth_mode: AuthMode;
  /** Optional write-only API key used only for this free `GET /models` preview; never persisted. */
  api_key?: string;
  profile_id?: string;
  credential_ref?: string | null;
  explicit_local_trust: boolean;
  extra_headers?: Record<string, string>;
}

export interface DiscoverHarnessModelsResult {
  model_details?: HarnessModelDetails[];
  discovered_models: string[];
  models_probe_url: string | null;
  error: string | null;
}

export interface TestHarnessProfileOptions {
  expected?: { revision: number; probe_generation: string; capability_version: number };
  model_id?: string;
  allow_metered_text_probe?: boolean;
  allow_metered_tool_probe?: boolean;
  cancel?: boolean;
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
  request<{ profiles: ManagedProviderProfile[]; local_credential_store?: boolean }>("GET", "/api/harness/profiles", undefined, signal);

export const upsertHarnessProfile = (spec: UpsertProfileSpec) =>
  request<ManagedProviderProfile>("POST", "/api/harness/profiles", spec);

export type HarnessSecretUpdate = { api_key: string; expected_revision: number } | { action: "import_legacy" | "remove_legacy"; expected_revision: number };

export const setHarnessProfileSecret = (id: string, update: HarnessSecretUpdate) =>
  request<ManagedProviderProfile>("PUT", `/api/harness/profiles/${q(id)}/secret`, update);

const revisionQuery = (revision?: number) => revision === undefined ? "" : `?expected_revision=${revision}`;

export const deleteHarnessProfile = (id: string, revision?: number) =>
  request<void>("DELETE", `/api/harness/profiles/${q(id)}${revisionQuery(revision)}`);

export const revokeHarnessProfile = (id: string, revision?: number) =>
  request<ManagedProviderProfile>("POST", `/api/harness/profiles/${q(id)}/revoke${revisionQuery(revision)}`);

export const testHarnessProfile = (
  id: string,
  options: TestHarnessProfileOptions = {},
  signal?: AbortSignal,
) =>
  request<ProfileConnectionTestResult>(
    "POST",
    `/api/harness/profiles/${q(id)}/test`,
    {
      ...(options.expected && { expected: options.expected }),
      ...(options.model_id !== undefined ? { model_id: options.model_id } : {}),
      allow_metered_text_probe: Boolean(options.allow_metered_text_probe),
      ...(options.allow_metered_tool_probe ? { allow_metered_tool_probe: true } : {}),
      ...(options.cancel ? { cancel: true } : {}),
    },
    signal,
  );

export const discoverHarnessModels = (payload: DiscoverHarnessModelsPayload, signal?: AbortSignal) =>
  request<DiscoverHarnessModelsResult>("POST", "/api/harness/discover-models", payload, signal);

export const getEffectiveHarnessModel = (scope: HarnessScopeQuery = {}, signal?: AbortSignal) =>
  request<EffectiveHarnessModelResponse>("GET", `/api/harness/effective-model${buildScopeQuery(scope)}`, undefined, signal);

export const setEffectiveHarnessModel = (payload: SetEffectiveHarnessModelPayload) =>
  request<EffectiveHarnessModelResponse>("PUT", "/api/harness/effective-model", payload);

export const harnessEndpoints = {
  listHarnessProfiles,
  upsertHarnessProfile,
  setHarnessProfileSecret,
  deleteHarnessProfile,
  revokeHarnessProfile,
  testHarnessProfile,
  discoverHarnessModels,
  getEffectiveHarnessModel,
  setEffectiveHarnessModel,
};
