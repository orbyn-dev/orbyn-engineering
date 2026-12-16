import { request } from "../../api";

const q = encodeURIComponent;

export type ClaudeAuthMethod = "claudeai" | "console" | "sso";

export type ClaudeAuthState =
  | "waiting_browser"
  | "waiting_code"
  | "verifying"
  | "signed_in"
  | "failed";

export interface ClaudeAuthLoginResponse {
  flow_id: string;
  url: string | null;
  accepts_code: boolean;
  state: ClaudeAuthState | string;
}

export interface ClaudeAuthStatusResponse {
  flow_id: string;
  state: ClaudeAuthState;
  url: string | null;
  accepts_code: boolean;
  error: string | null;
}

export interface ClaudeAuthOkResponse {
  ok: boolean;
}

export interface ClaudeRouterTokenStatus {
  saved: boolean;
}

/** Starts an in-app Claude auth flow for the given engine/instance id. */
export function startClaudeAuthLogin(
  engineId: string,
  method: ClaudeAuthMethod,
  signal?: AbortSignal,
): Promise<ClaudeAuthLoginResponse> {
  return request<ClaudeAuthLoginResponse>(
    "POST",
    `/api/engines/${q(engineId)}/auth/login`,
    { method },
    signal,
  );
}

/** Submits a one-time code pasted from the remote browser sign-in flow. */
export function submitClaudeAuthCode(
  engineId: string,
  flowId: string,
  code: string,
  signal?: AbortSignal,
): Promise<ClaudeAuthOkResponse> {
  return request<ClaudeAuthOkResponse>(
    "POST",
    `/api/engines/${q(engineId)}/auth/code`,
    { flow_id: flowId, code },
    signal,
  );
}

/** Polls the current state of an active Claude auth flow. */
export function getClaudeAuthStatus(
  engineId: string,
  flowId: string,
  signal?: AbortSignal,
): Promise<ClaudeAuthStatusResponse> {
  return request<ClaudeAuthStatusResponse>(
    "GET",
    `/api/engines/${q(engineId)}/auth/status?flow_id=${q(flowId)}`,
    undefined,
    signal,
  );
}

/** Cancels an in-flight Claude auth flow. */
export function cancelClaudeAuth(
  engineId: string,
  flowId: string,
  signal?: AbortSignal,
): Promise<ClaudeAuthOkResponse> {
  return request<ClaudeAuthOkResponse>(
    "POST",
    `/api/engines/${q(engineId)}/auth/cancel`,
    { flow_id: flowId },
    signal,
  );
}

/** Signs out of the given Claude engine/instance. */
export function logoutClaudeAuth(
  engineId: string,
  signal?: AbortSignal,
): Promise<ClaudeAuthOkResponse> {
  return request<ClaudeAuthOkResponse>(
    "POST",
    `/api/engines/${q(engineId)}/auth/logout`,
    undefined,
    signal,
  );
}

/** Checks whether a router auth token is saved in the OS keychain for this engine/instance. */
export function getClaudeRouterTokenStatus(
  engineId: string,
  signal?: AbortSignal,
): Promise<ClaudeRouterTokenStatus> {
  return request<ClaudeRouterTokenStatus>(
    "GET",
    `/api/engines/${q(engineId)}/router-token`,
    undefined,
    signal,
  );
}

/** Saves a router auth token into the OS keychain for this engine/instance. */
export function saveClaudeRouterToken(
  engineId: string,
  token: string,
  signal?: AbortSignal,
): Promise<ClaudeRouterTokenStatus> {
  return request<ClaudeRouterTokenStatus>(
    "PUT",
    `/api/engines/${q(engineId)}/router-token`,
    { token },
    signal,
  );
}

/** Clears the saved router auth token from the OS keychain for this engine/instance. */
export function deleteClaudeRouterToken(
  engineId: string,
  signal?: AbortSignal,
): Promise<ClaudeRouterTokenStatus> {
  return request<ClaudeRouterTokenStatus>(
    "DELETE",
    `/api/engines/${q(engineId)}/router-token`,
    undefined,
    signal,
  );
}
