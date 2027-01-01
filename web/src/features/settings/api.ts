// The one door this feature uses to reach the API client. Named operations and
// hooks live here; no file in the feature calls the transport directly.
import { api, request } from "../../api/client";
import { notifyRedactionChanged, readRedactionLedger, readSecrets } from "../../api/redaction";
import type {
  AcpRegistryEntry,
  CleanupReport,
  Diagnostics,
  EngineInstalls,
  ForgeStatus,
  KeybindingsView,
  OtlpResult,
  ProviderList,
  ScheduledTask,
  Thread,
} from "../../api/types";
import type { BrowserProfile } from "../../generated/BrowserProfile";
import type { CodexAuthStartRequest } from "../../generated/CodexAuthStartRequest";
import type { CodexAuthStatus } from "../../generated/CodexAuthStatus";
import type { CodexManagedRuntimeStatus } from "../../generated/CodexManagedRuntimeStatus";
import type { CodexMcpOauthRequest } from "../../generated/CodexMcpOauthRequest";
import type { CodexMcpOauthResponse } from "../../generated/CodexMcpOauthResponse";
import type { CustomEngine } from "../../generated/CustomEngine";
import type { AcpNativeSessionImported } from "../../generated/AcpNativeSessionImported";
import type { AcpNativeSessionPage } from "../../generated/AcpNativeSessionPage";
import type { AcpSessionCapabilities } from "../../generated/AcpSessionCapabilities";
import type { HistoryScan } from "../../generated/HistoryScan";
import type { HistorySessionImported } from "../../generated/HistorySessionImported";
import type { KeybindingReset } from "../../generated/KeybindingReset";
import type { ProjectScopeCatalog } from "../../generated/ProjectScopeCatalog";
import type { RecentRequests } from "../../generated/RecentRequests";
import type { RedactionPatternDetail } from "../../generated/RedactionPatternDetail";
import type { RedactionPatternInput } from "../../generated/RedactionPatternInput";
import type { RedactionPatternTest } from "../../generated/RedactionPatternTest";
import type { RedactionPatternTestInput } from "../../generated/RedactionPatternTestInput";
import type { RedactionSettings } from "../../generated/RedactionSettings";
import type { RedactionSurfaceChange } from "../../generated/RedactionSurfaceChange";
import type { TextGenerators } from "../../generated/TextGenerators";
import type { TriagePlaybook } from "../../generated/TriagePlaybook";
import type { VaultCreateItemInput } from "../../generated/VaultCreateItemInput";
import type { VaultItemCategory } from "../../generated/VaultItemCategory";
import type { VaultItemSummary } from "../../generated/VaultItemSummary";
import type { VaultListResponse } from "../../generated/VaultListResponse";
import type { VaultRevealResponse } from "../../generated/VaultRevealResponse";
import type { VaultUpdateItemInput } from "../../generated/VaultUpdateItemInput";

const q = encodeURIComponent;

const plannerPath = "/api/connected/planner";
export function readPlannerConnection(signal: AbortSignal) {
  return request<{ connected: boolean; created_at: string | null }>("GET", plannerPath, undefined, signal);
}

export function createPlannerCode(signal: AbortSignal) {
  return request<{ token: string }>("POST", plannerPath, undefined, signal);
}

export function removePlannerCode(signal: AbortSignal) {
  return request<void>("DELETE", plannerPath, undefined, signal);
}

/** The grouped provider list: labels and rows the router's own facts give (Providers page). */
export function listProviders(signal?: AbortSignal) {
  return request<ProviderList>("GET", "/api/providers", undefined, signal);
}

/** One account's model list with hidden models kept, so Settings can show their names. */
export function listEngineModelsIncludingHidden(engine: string, signal?: AbortSignal) {
  return api.models(engine, signal, false, true);
}

/** Every enabled engine with its text-generator models and the choice for this scope. */
export function listTextGenerators(project: string | null, signal?: AbortSignal) {
  return request<TextGenerators>("GET", project === null ? "/api/text-generators" : `/api/text-generators?project=${q(project)}`, undefined, signal);
}

export { queryPreferences, updatePreferences } from "../../api/preferences";

export function queryProjectScopes(body: unknown, signal?: AbortSignal) {
  return request<ProjectScopeCatalog>("POST", "/api/settings/project-scopes", body, signal);
}

export function listProjectThreads(projectId: string, archived: boolean, signal?: AbortSignal) {
  const suffix = archived ? "&archived=true" : "";
  return request<Thread[]>("GET", `/api/threads?project_id=${q(projectId)}${suffix}`, undefined, signal);
}

export function listScheduledTasks(signal?: AbortSignal) {
  return request<ScheduledTask[]>("GET", "/api/tasks", undefined, signal);
}

export function saveScheduledTask(taskId: string | null, body: unknown) {
  return request<ScheduledTask>(taskId ? "PUT" : "POST", taskId ? `/api/tasks/${q(taskId)}` : "/api/tasks", body);
}

export function deleteScheduledTask(taskId: string) {
  return request("DELETE", `/api/tasks/${q(taskId)}`);
}

export function setScheduledTaskEnabled(taskId: string, enabled: boolean) {
  return request("POST", `/api/tasks/${q(taskId)}/enabled`, { enabled });
}

export function readKeybindings(signal?: AbortSignal) {
  return request<KeybindingsView>("GET", "/api/keybindings", undefined, signal);
}

export function saveKeybinding(body: unknown) {
  return request<KeybindingsView>("POST", "/api/keybindings", body);
}

/** Drops the person's own rule for a command and context, so the built-in key shows again. */
export function resetKeybinding(body: KeybindingReset) {
  return request<KeybindingsView>("POST", "/api/keybindings/reset", body);
}

export function readDiagnostics(signal?: AbortSignal) {
  return request<Diagnostics>("GET", "/api/diagnostics", undefined, signal);
}

export function repairDatabase() {
  return request("POST", "/api/diagnostics/repair");
}

export function stopServiceProcess(pid: number) {
  return request("POST", `/api/diagnostics/processes/${pid}/stop`);
}

/** Pauses a process this service started; `started` is the row's own start time. */
export function pauseServiceProcess(pid: number, started: number) {
  return request("POST", `/api/diagnostics/processes/${pid}/pause`, { started });
}

/** Resumes a process this service paused; `started` is the row's own start time. */
export function resumeServiceProcess(pid: number, started: number) {
  return request("POST", `/api/diagnostics/processes/${pid}/resume`, { started });
}

/** The service's newest request timings, newest first; read only when the group opens. */
export function readRecentRequests(signal?: AbortSignal) {
  return request<RecentRequests>("GET", "/api/diagnostics/trace", undefined, signal);
}

export function sendOtlp(url: string) {
  return request<OtlpResult>("POST", "/api/diagnostics/otlp", { url });
}

export function readCleanupReport(signal?: AbortSignal) {
  return request<CleanupReport | null>("GET", "/api/storage/cleanup", undefined, signal);
}

/** Runs the cleanup; `kinds` limits it to those entry kinds (worktree, artifact, log), none means every kind. */
export function runCleanup(kinds?: string[]) {
  return request<CleanupReport>("POST", "/api/storage/cleanup", kinds ? { kinds } : undefined);
}

export function scanHistory() {
  return request<HistoryScan>("GET", "/api/history/sessions");
}

export function importHistorySession(engine: string, sessionId: string) {
  return request<HistorySessionImported>("POST", "/api/history/import", { engine, session_id: sessionId });
}

export function listRegistry(query: string, signal?: AbortSignal) {
  return request<AcpRegistryEntry[]>("GET", `/api/acp/registry?q=${q(query)}`, undefined, signal);
}

/** What installs, updates and removals of one engine did, and the vendor's install page while it is missing. */
export function engineInstalls(engineId: string, signal?: AbortSignal) {
  return request<EngineInstalls>("GET", `/api/engines/${q(engineId)}/installs`, undefined, signal);
}

export function addRegistryEntry(id: string, distribution: string | undefined) {
  return request("POST", `/api/acp/registry/${q(id)}`, { distribution });
}

export function removeRegistryEntry(id: string) {
  return request("DELETE", `/api/acp/registry/${q(id)}`);
}

export interface AcpAuthVar {
  name: string;
  label?: string;
  secret: boolean;
  optional: boolean;
}

export interface AcpAuthMethod {
  id: string;
  name: string;
  description?: string;
  kind: "agent" | "terminal" | "env_var";
  args?: string[];
  vars?: AcpAuthVar[];
}

export interface AcpAgentAuthStatus {
  agent_id: string;
  methods: AcpAuthMethod[];
  can_logout: boolean;
  can_configure_providers: boolean;
  saved_secret_keys: string[];
}

export type AcpAgentAuthLoginInput =
  | { type: "env_var"; method_id?: string; vars: Record<string, string> }
  | { type: "agent"; method_id: string }
  | { type: "terminal"; method_id?: string };

export interface AcpAgentAuthLoginResult {
  agent_id: string;
  status: string;
  auth_url?: string;
  message?: string;
  command?: string;
  args?: string[];
  saved_secret_keys?: string[];
}

export interface AcpAgentAuthLogoutResult {
  agent_id: string;
  logged_out: boolean;
  cleared_keys?: string[];
}

export interface AcpAgentProvider {
  id: string;
  name?: string | null;
  enabled?: boolean;
  configured?: boolean;
}

export interface AcpAgentProvidersResponse {
  providers: AcpAgentProvider[];
}

export function updateRegistryEntry(id: string) {
  return request<CustomEngine>("POST", `/api/acp/registry/${q(id)}/update`);
}

export function acpAgentAuthStatus(id: string, signal?: AbortSignal) {
  return request<AcpAgentAuthStatus>("GET", `/api/acp/registry/${q(id)}/auth`, undefined, signal);
}

export function acpAgentAuthLogin(id: string, body: AcpAgentAuthLoginInput) {
  return request<AcpAgentAuthLoginResult>("POST", `/api/acp/registry/${q(id)}/auth/login`, body);
}

export function acpAgentAuthLogout(id: string) {
  return request<AcpAgentAuthLogoutResult>("POST", `/api/acp/registry/${q(id)}/auth/logout`);
}

export function listAcpAgentProviders(id: string, signal?: AbortSignal) {
  return request<AcpAgentProvidersResponse>("GET", `/api/acp/registry/${q(id)}/providers`, undefined, signal);
}

export function setAcpAgentProvider(id: string, body: { provider_id: string; config?: Record<string, unknown> }) {
  return request<AcpAgentProvidersResponse>("POST", `/api/acp/registry/${q(id)}/providers/set`, body);
}

export function disableAcpAgentProvider(id: string, body: { provider_id: string }) {
  return request<AcpAgentProvidersResponse>("POST", `/api/acp/registry/${q(id)}/providers/disable`, body);
}

export function readTriagePlaybook() {
  return request<TriagePlaybook>("GET", "/api/triage/playbook");
}

export function listForges(signal?: AbortSignal) {
  return request<ForgeStatus[]>("GET", "/api/forges?rescan=true", undefined, signal);
}

export { checkRepositoryAccess, setRepositoryForge } from "../../api/forgeAccess";
export { forgeIdentityEndpoints } from "../../api/endpoints/forgeIdentities";

export function nativeSessionCapabilities(engineId: string, signal?: AbortSignal) {
  return request<AcpSessionCapabilities>("GET", `/api/engines/${q(engineId)}/native-sessions/capabilities`, undefined, signal);
}

export function listNativeSessions(engineId: string, query: string, signal?: AbortSignal) {
  return request<AcpNativeSessionPage>("GET", `/api/engines/${q(engineId)}/native-sessions${query}`, undefined, signal);
}

export function importNativeSession(engineId: string, body: unknown, signal?: AbortSignal) {
  return request<AcpNativeSessionImported>("POST", `/api/engines/${q(engineId)}/native-sessions/import`, body, signal);
}

export function deleteNativeSession(engineId: string, body: { project_id: string; session_id: string }, signal?: AbortSignal) {
  return request("POST", `/api/engines/${q(engineId)}/native-sessions/delete`, body, signal);
}

export { ApiFailure, NETWORK_ERROR, api, authHeaders, request } from "../../api/client";
export { serviceUrl } from "../../api/origin";
export { semStatus } from "../../api/sem";
export { inDesktopApp, onShellChange } from "../../api/shell";
export { SseParser } from "../../api/sse";

// Settings › Secrets. Every write answers with the whole view.
export { readRedactionLedger, readSecrets };

const notify = (settings: RedactionSettings) => {
  notifyRedactionChanged(settings);
  return settings;
};

export function changeSecretSurfaces(change: RedactionSurfaceChange) {
  return request<RedactionSettings>("PUT", "/api/settings/secrets/surfaces", change).then(notify);
}

export function changeSecretFormat(id: string, enabled: boolean) {
  return request<RedactionSettings>("PUT", `/api/settings/secrets/formats/${q(id)}`, { enabled }).then(notify);
}

export function changeSecretProject(id: string, redaction: boolean) {
  return request<RedactionSettings>("PUT", `/api/settings/secrets/projects/${q(id)}`, { redaction }).then(notify);
}

export function saveSecretPattern(id: string | null, input: RedactionPatternInput) {
  return request<RedactionSettings>(id ? "PUT" : "POST", id ? `/api/settings/secrets/patterns/${q(id)}` : "/api/settings/secrets/patterns", input).then(notify);
}

export function deleteSecretPattern(id: string) {
  return request<RedactionSettings>("DELETE", `/api/settings/secrets/patterns/${q(id)}`).then(notify);
}

export function trySecretPattern(input: RedactionPatternTestInput, signal?: AbortSignal) {
  return request<RedactionPatternTest>("POST", "/api/settings/secrets/patterns/test", input, signal);
}

/** One pattern with its text: only the edit dialog the person opens reads it. */
export function readSecretPattern(id: string, signal?: AbortSignal) {
  return request<RedactionPatternDetail>("GET", `/api/settings/secrets/patterns/${q(id)}`, undefined, signal);
}

// 100% local encrypted Vault (#4638); list/create/update return masked previews only.
export const listVaultItems = (category?: VaultItemCategory | "all", signal?: AbortSignal) =>
  request<VaultListResponse>("GET", `/api/vault/items${category && category !== "all" ? `?category=${q(category)}` : ""}`, undefined, signal);
export const createVaultItem = (input: VaultCreateItemInput) => request<VaultItemSummary>("POST", "/api/vault/items", input);
export const updateVaultItem = (id: string, input: VaultUpdateItemInput) => request<VaultItemSummary>("PATCH", `/api/vault/items/${q(id)}`, input);
export const deleteVaultItem = (id: string) => request<void>("DELETE", `/api/vault/items/${q(id)}`);
export const revealVaultItem = (id: string) => request<VaultRevealResponse>("POST", `/api/vault/items/${q(id)}/reveal`, {});

export function createBrowserProfile(name: string) {
  return request<BrowserProfile>("POST", "/api/browser-profiles", { name });
}

/** Changes the stored name only, so a profile open in a tab can be renamed. */
export function renameBrowserProfile(id: string, name: string) {
  return request<BrowserProfile>("POST", `/api/browser-profiles/${q(id)}/rename`, { name });
}

/** Empties cookies, storage and history; the profile and its name stay. */
export function clearBrowserProfile(id: string) {
  return request<void>("POST", `/api/browser-profiles/${q(id)}/clear`);
}

export function deleteBrowserProfile(id: string) {
  return request<void>("DELETE", `/api/browser-profiles/${q(id)}`);
}

export interface ResetAppResult {
  reset: boolean;
  preserved_repos: boolean;
}

/** Erases local app data (threads, Crew teams, saved settings and caches) without touching code folders on disk. */
export function resetAppData(confirm: string) {
  return request<ResetAppResult>("POST", "/api/settings/reset-app", { confirm });
}

export function codexAuthStatus(engineId: string, signal?: AbortSignal): Promise<CodexAuthStatus> {
  return request<CodexAuthStatus>("GET", `/api/engines/${q(engineId)}/codex-auth`, undefined, signal);
}

export function startCodexAuth(engineId: string, body: CodexAuthStartRequest): Promise<CodexAuthStatus> {
  return request<CodexAuthStatus>("POST", `/api/engines/${q(engineId)}/codex-auth/start`, body);
}

export function cancelCodexAuth(engineId: string): Promise<CodexAuthStatus> {
  return request<CodexAuthStatus>("POST", `/api/engines/${q(engineId)}/codex-auth/cancel`);
}

export function logoutCodexAuth(engineId: string): Promise<CodexAuthStatus> {
  return request<CodexAuthStatus>("POST", `/api/engines/${q(engineId)}/codex-auth/logout`);
}

export function startCodexMcpOauth(engineId: string, body: CodexMcpOauthRequest): Promise<CodexMcpOauthResponse> {
  return request<CodexMcpOauthResponse>("POST", `/api/engines/${q(engineId)}/codex-auth/mcp-oauth`, body);
}

export function installManagedCodex(engineId: string): Promise<CodexManagedRuntimeStatus> {
  return request<CodexManagedRuntimeStatus>("POST", `/api/engines/${q(engineId)}/codex-auth/install-managed`);
}
