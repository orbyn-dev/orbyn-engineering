import { request } from "../../../../api/client";

export type AntigravityAuthMethod =
  | "oauth-personal"
  | "oauth-business"
  | "gemini-api-key"
  | "agent-platform";

export type AntigravityAuthFlowPhase =
  | "idle"
  | "starting"
  | "waiting"
  | "verifying"
  | "succeeded"
  | "failed"
  | "cancelled";

export interface AntigravityAuthFlow {
  phase: AntigravityAuthFlowPhase;
  authorization_url: string | null;
  message: string | null;
}

export interface AntigravityRuntime {
  installed: boolean;
  source: "path" | "managed" | "none";
  version: string | null;
  path: string | null;
  managed_installed: boolean;
  managed_version: string | null;
}

export interface AntigravityStatus {
  instance_id: string;
  auth_method: AntigravityAuthMethod;
  signed_in: boolean;
  gcp_project: string | null;
  gcp_location: string | null;
  gemini_key_saved: boolean;
  vertex_key_saved: boolean;
  auth_flow: AntigravityAuthFlow;
  runtime: AntigravityRuntime;
}

export interface AntigravityConfigInput {
  instance_id?: string;
  auth_method: AntigravityAuthMethod;
  gcp_project?: string;
  gcp_location?: string;
  api_key?: string;
  clear_api_key?: boolean;
}

const BASE = "/api/engines/antigravity";

function withInstance(path: string, instanceId?: string): string {
  if (!instanceId) return path;
  return `${path}?instance_id=${encodeURIComponent(instanceId)}`;
}

export function getAntigravityStatus(instanceId?: string, signal?: AbortSignal): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("GET", withInstance(`${BASE}/status`, instanceId), undefined, signal);
}

export function saveAntigravityConfig(body: AntigravityConfigInput): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("PUT", `${BASE}/config`, body);
}

export function startAntigravityAuth(body: {
  instance_id?: string;
  auth_method?: AntigravityAuthMethod;
}): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("POST", `${BASE}/auth/start`, body);
}

export function submitAntigravityAuth(body: {
  instance_id?: string;
  code_or_url: string;
}): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("POST", `${BASE}/auth/submit`, body);
}

export function cancelAntigravityAuth(body: { instance_id?: string }): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("POST", `${BASE}/auth/cancel`, body);
}

export function logoutAntigravity(body: { instance_id?: string }): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("POST", `${BASE}/auth/logout`, body);
}

export function installAntigravityRuntime(instanceId?: string): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("POST", withInstance(`${BASE}/runtime/install`, instanceId), {});
}

export function removeAntigravityRuntime(instanceId?: string): Promise<AntigravityStatus> {
  return request<AntigravityStatus>("DELETE", withInstance(`${BASE}/runtime`, instanceId));
}
