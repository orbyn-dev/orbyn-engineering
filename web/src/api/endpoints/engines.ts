import { request } from "./transport.ts";
import type { AppUpdateRequest } from "../../generated/AppUpdateRequest";
import type { BehaviorWriteResult } from "../../generated/BehaviorWriteResult";
import type { BinaryProbe } from "../../generated/BinaryProbe";
import type { ConnectionTestResult } from "../../generated/ConnectionTestResult";
import type { DependencyHealth } from "../../generated/DependencyHealth";
import type { EngineControlMatrix } from "../../generated/EngineControlMatrix";
import type { EngineUpdateOutcome } from "../../generated/EngineUpdateOutcome";
import type { GateHistorySummary } from "../../generated/GateHistorySummary";
import type { OrgBillingConnectRequest } from "../../generated/OrgBillingConnectRequest";
import type { OrgBillingConnection } from "../../generated/OrgBillingConnection";
import type { OrgBillingDisconnectResponse } from "../../generated/OrgBillingDisconnectResponse";
import type { OrgBillingOverview } from "../../generated/OrgBillingOverview";
import type { OrgBillingReconciliationReport } from "../../generated/OrgBillingReconciliationReport";
import type { ProbeBinary } from "../../generated/ProbeBinary";
import type { ProjectRoleDefaults } from "../../generated/ProjectRoleDefaults";
import type { ProviderConfigApplyResult } from "../../generated/ProviderConfigApplyResult";
import type { ProviderConfigPreview } from "../../generated/ProviderConfigPreview";
import type { ProviderConfigPreviewRequest } from "../../generated/ProviderConfigPreviewRequest";
import type { ProviderConfigResetRequest } from "../../generated/ProviderConfigResetRequest";
import type { ProviderConfigRestoreRequest } from "../../generated/ProviderConfigRestoreRequest";
import type { ProviderConfigView } from "../../generated/ProviderConfigView";
import type { ProviderBehaviorView } from "../../generated/ProviderBehaviorView";
import type { ProviderConfigWriteRequest } from "../../generated/ProviderConfigWriteRequest";
import type { ProviderExecutableRequest } from "../../generated/ProviderExecutableRequest";
import type { ProviderExecutableView } from "../../generated/ProviderExecutableView";
import type { ProviderInstanceBinding } from "../../generated/ProviderInstanceBinding";
import type { ProviderInstanceBindingResult } from "../../generated/ProviderInstanceBindingResult";
import type { ProviderInstanceEndpointRequest } from "../../generated/ProviderInstanceEndpointRequest";
import type { ProviderInstanceRebindRequest } from "../../generated/ProviderInstanceRebindRequest";
import type { ProviderReadiness } from "../../generated/ProviderReadiness";
import type { SetProviderBehavior } from "../../generated/SetProviderBehavior";
import type { SetRoleDefault } from "../../generated/SetRoleDefault";
import type { SkillPackStatus } from "../../generated/SkillPackStatus";
import type { TaskRun } from "../../generated/TaskRun";
import type { WebhookAddress } from "../../generated/WebhookAddress";
import type { WebhookDelivery } from "../../generated/WebhookDelivery";
import type { WebhookEndpoint } from "../../generated/WebhookEndpoint";
import type {
  ApplyAllResult,
  CleanupPreview,
  CursorAuthCancelResponse,
  CursorAuthLoginRequest,
  CursorAuthLoginStart,
  CursorAuthLogoutResponse,
  CursorAuthStatus,
  CustomEngine,
  EditorInfo,
  EngineFeedbackReceipt,
  EngineFeedbackRequest,
  EngineLimits,
  EngineModels,
  EngineStatus,
  ModelInfo,
  EngineTools,
  InstanceSecretStatus,
  KeybindingsView,
  LimitsOverview,
  NativeSessionCount,
  ScheduledTask,
  ServerInfo,
  ServerSettings,
  ShellAction,
  ShellStatus,
  UpdateStatus,
  UsageReport,
  UsageRequestPage,
  UsageScanProgress,
  AgentUsagePage, UsageSessionPage,
} from "../types";

const q = encodeURIComponent;

export const engineEndpoints = {
  /** Whether GitHub and each provider's service answer from this machine. Asked for, never polled by the service. */
  dependencyHealth: (signal?: AbortSignal) =>
    request<DependencyHealth>("GET", "/api/health/dependencies", undefined, signal),
  /** Whether a program path runs, and its version. Runs `--version` with no shell, for at most five seconds. */
  probeBinary: (path: string) =>
    request<BinaryProbe>("POST", "/api/engines/probe-binary", { path } satisfies ProbeBinary),
  /** How many conversations an engine keeps in its own history folder. */
  nativeSessionCount: (engineId: string, signal?: AbortSignal) =>
    request<NativeSessionCount>("GET", `/api/engines/${q(engineId)}/native-sessions/count`, undefined, signal),
  /** What Delete now, or Delete settled worktrees, would remove: counts and sizes. Changes nothing. `kinds` limits it to those entry kinds. */
  storageCleanupPreview: (signal?: AbortSignal, kinds?: string[]) =>
    request<CleanupPreview>("GET", `/api/storage/cleanup/preview${kinds ? `?kinds=${kinds.map(encodeURIComponent).join(",")}` : ""}`, undefined, signal),
  /** A task's last 50 firings, newest first. */
  taskRuns: (taskId: string, signal?: AbortSignal) =>
    request<TaskRun[]>("GET", `/api/tasks/${q(taskId)}/runs`, undefined, signal),
  /** Whether the webhook takes requests and its address up to the token, which is never returned. */
  taskWebhook: (taskId: string, signal?: AbortSignal) =>
    request<WebhookAddress>("GET", `/api/tasks/${q(taskId)}/webhook`, undefined, signal),
  /** Every scheduled task, with when it last ran. */
  tasks: (signal?: AbortSignal) => request<ScheduledTask[]>("GET", "/api/tasks", undefined, signal),
  /** Starts a task's run now, outside its schedule. */
  runTask: (taskId: string) => request<void>("POST", `/api/tasks/${q(taskId)}/run`),
  /** What a task's webhook received, newest first, each with the sender the headers name when they name one. */
  taskDeliveries: (taskId: string, signal?: AbortSignal) =>
    request<WebhookDelivery[]>("GET", `/api/tasks/${q(taskId)}/deliveries`, undefined, signal),
  /** Issues a new webhook address. The old one stops working, and the new one is returned only here. */
  rotateTaskWebhook: (taskId: string) =>
    request<WebhookEndpoint>("POST", `/api/tasks/${q(taskId)}/webhook`),
  /** The same for Settings: an engine, without a thread. */
  engineTools: (engine: string, refresh = false, signal?: AbortSignal) =>
    request<EngineTools>("GET", `/api/engines/${q(engine)}/tools${refresh ? "?refresh=1" : ""}`, undefined, signal),
  keybindings: (signal?: AbortSignal) =>
    request<KeybindingsView>("GET", "/api/keybindings", undefined, signal, { share: true }),
  usage: (days: number, signal?: AbortSignal, device?: string) =>
    request<UsageReport>("GET", `/api/usage?days=${days}${device && device !== "all" ? `&device=${q(device)}` : ""}`, undefined, signal),
  refreshUsage: (days: number, device?: string) =>
    request<UsageReport>("POST", `/api/usage/refresh?days=${days}${device && device !== "all" ? `&device=${q(device)}` : ""}`),
  /** Files done against files total per engine while a usage scan runs (a refresh during a scan joins it). */
  usageScan: (signal?: AbortSignal) => request<UsageScanProgress>("GET", "/api/usage/scan", undefined, signal),
  /** Request-level usage rows: identity, canonical counters and reported/estimated cost. Newest first. */
  usageRequests: (days: number, before?: number, signal?: AbortSignal) =>
    request<UsageRequestPage>(
      "GET",
      `/api/usage/requests?days=${days}${before === undefined ? "" : `&before=${before}`}`,
      undefined,
      signal,
    ),
  /** Per-session cumulative usage, context occupancy and timing. `thread` narrows to one session. */
  usageSessions: (days?: number, thread?: string, signal?: AbortSignal) => {
    const params = new URLSearchParams();
    if (days !== undefined) params.set("days", String(days));
    if (thread) params.set("thread", thread);
    const query = params.toString();
    return request<UsageSessionPage>("GET", `/api/usage/sessions${query ? `?${query}` : ""}`, undefined, signal);
  },
  /** Per-agent totals over effective local request rows. Local only; optional engine narrows one family. */
  usageAgents: (days?: number, engine?: string, signal?: AbortSignal) => {
    const params = new URLSearchParams();
    if (days !== undefined) params.set("days", String(days));
    if (engine) params.set("engine", engine);
    const query = params.toString();
    return request<AgentUsagePage>("GET", `/api/usage/agents${query ? `?${query}` : ""}`, undefined, signal);
  },
  /** Optional organization billing connections (never secrets) and provider capability declarations. */
  orgBilling: (signal?: AbortSignal) =>
    request<OrgBillingOverview>("GET", "/api/usage/billing/org", undefined, signal),
  /** Saves a separate Admin API key and metadata only; reconciliation is a separate read. */
  orgBillingConnect: (provider: string, body: OrgBillingConnectRequest) =>
    request<OrgBillingConnection>("PUT", `/api/usage/billing/org/${q(provider)}`, body),
  /** Removes the stored Admin API key and connection metadata. */
  orgBillingDisconnect: (provider: string) =>
    request<OrgBillingDisconnectResponse>("DELETE", `/api/usage/billing/org/${q(provider)}`),
  /** Fetches provider organization statements and reconciles them against local measured rows. */
  orgBillingReconcile: (provider: string, since?: string, until?: string, signal?: AbortSignal) => {
    const params = new URLSearchParams();
    if (since) params.set("since", since);
    if (until) params.set("until", until);
    const query = params.toString();
    return request<OrgBillingReconciliationReport>(
      "GET",
      `/api/usage/billing/org/${q(provider)}/reconcile${query ? `?${query}` : ""}`,
      undefined,
      signal,
    );
  },
  engineLimits: (engine: string, force: boolean, signal?: AbortSignal) =>
    request<EngineLimits>("GET", `/api/engines/${q(engine)}/limits${force ? "?force=true" : ""}`, undefined, signal),
  limits: (force: boolean, signal?: AbortSignal) =>
    request<LimitsOverview>("GET", `/api/limits${force ? "?force=true" : ""}`, undefined, signal),
  /** `refresh` reads now, whatever the service has kept, for a check the person asked for. */
  updates: (signal?: AbortSignal, refresh = false) =>
    request<UpdateStatus>("GET", `/api/updates${refresh ? "?refresh=1" : ""}`, undefined, signal),
  shell: (signal?: AbortSignal, fresh = false) =>
    request<ShellStatus>("GET", "/api/shell", undefined, signal, { share: true, fresh }),
  shellAction: (action: ShellAction) => request<void>("POST", "/api/shell/actions", { action }),
  checkUpdates: () => request<UpdateStatus>("POST", "/api/updates/check"),
  applyAppUpdate: (update: AppUpdateRequest) => request<void>("POST", "/api/updates/app/apply", update),
  downloadAppUpdate: (update: AppUpdateRequest) => request<void>("POST", "/api/updates/app/download", update),
  applyAllUpdates: () => request<ApplyAllResult>("POST", "/api/updates/apply-all"),
  settings: (signal?: AbortSignal) =>
    request<ServerSettings>("GET", "/api/settings", undefined, signal),
  putSettings: (body: ServerSettings) => request<ServerSettings>("PUT", "/api/settings", body),
  /** Changes some settings on top of what the service holds now. PUT replaces everything,
   * so building the body from a screen's older copy could undo someone else's change. */
  updateSettings: async (change: (current: ServerSettings) => ServerSettings) =>
    engineEndpoints.putSettings(change(await engineEndpoints.settings())),

  skills: (signal?: AbortSignal) => request<SkillPackStatus>("GET", "/api/skills", undefined, signal),
  info: (signal?: AbortSignal) =>
    request<ServerInfo>("GET", "/api/info", undefined, signal, { share: true }),
  signIn: (key: string) => request<void>("POST", "/auth/session", { key }),
  editors: (signal?: AbortSignal) => request<EditorInfo[]>("GET", "/api/editors", undefined, signal, { share: true }),

  engines: (signal?: AbortSignal) =>
    request<EngineStatus[]>("GET", "/api/engines", undefined, signal),
  models: (engine: string, signal?: AbortSignal, refresh = false, includeHidden = false) => {
    const query = [refresh ? "refresh=true" : "", includeHidden ? "include_hidden=true" : ""].filter(Boolean).join("&");
    return request<EngineModels>("GET", `/api/engines/${q(engine)}/models${query ? `?${query}` : ""}`, undefined, signal);
  },
  /** Replaces one account's ordered favourite model IDs (empty clears) and returns the saved readback. */
  setModelFavorites: (engine: string, favorites: string[]) =>
    request<{ engine: string; favorites: string[]; models?: ModelInfo[] }>("PUT", `/api/engines/${q(engine)}/models/favorites`, { favorites }),
  /** The engine control matrix: what each engine truthfully supports for model, reasoning and billing. */
  capabilities: (signal?: AbortSignal) =>
    request<EngineControlMatrix>("GET", "/api/engines/capabilities", undefined, signal),
  /** One shared readiness record for an engine (the same answer Crew setup and every picker read). */
  readiness: (engine: string, signal?: AbortSignal, refresh = false) =>
    request<ProviderReadiness>("GET", `/api/engines/${q(engine)}/readiness${refresh ? "?refresh=true" : ""}`, undefined, signal),
  sendFeedback: (engine: string, body: EngineFeedbackRequest) =>
    request<EngineFeedbackReceipt>("POST", `/api/engines/${q(engine)}/feedback`, body),
  refreshEngines: () => request<EngineStatus[]>("POST", "/api/engines/refresh"),
  updateEngine: (id: string) => request<void>("POST", `/api/engines/${q(id)}/update`),
  updateAllEngines: () => request<EngineUpdateOutcome[]>("POST", "/api/engines/update-all"),
  installEngine: (id: string) => request<EngineStatus>("POST", `/api/engines/${q(id)}/install`),
  installRecommended: (id: string) => request<void>("POST", `/api/engines/${q(id)}/install-recommended`),
  addCustomEngine: (body: CustomEngine) =>
    request<EngineStatus>("POST", "/api/engines/custom", body),
  removeCustomEngine: (id: string) => request<void>("DELETE", `/api/engines/custom/${q(id)}`),

  /** Stored secret key names for one provider instance (never returns values). */
  instanceSecretKeys: (id: string, signal?: AbortSignal) =>
    request<InstanceSecretStatus>("GET", `/api/settings/provider-instances/${q(id)}/secrets`, undefined, signal),
  /** Stores or updates one write-only secret in the OS keychain for a provider instance. */
  saveInstanceSecret: (id: string, key: string, value: string) =>
    request<InstanceSecretStatus>("PUT", `/api/settings/provider-instances/${q(id)}/secrets/${q(key)}`, { value }),
  /** Removes one secret from the OS keychain for a provider instance. */
  removeInstanceSecret: (id: string, key: string) =>
    request<InstanceSecretStatus>("DELETE", `/api/settings/provider-instances/${q(id)}/secrets/${q(key)}`),

  /** Effective configuration ownership for an engine or named connection. Read-only; never echoes unknown fields or secrets. */
  providerConfig: (engineId: string, signal?: AbortSignal) =>
    request<ProviderConfigView>("GET", `/api/engines/${q(engineId)}/config`, undefined, signal),
  /** A validated preview of managed-key edits against the current profile; nothing is written. */
  previewProviderConfig: (engineId: string, body: ProviderConfigPreviewRequest, signal?: AbortSignal) =>
    request<ProviderConfigPreview>("POST", `/api/engines/${q(engineId)}/config/preview`, body satisfies ProviderConfigPreviewRequest, signal),
  /** Writes managed-key edits atomically; a stale generation is refused with 409 `config_conflict`. */
  writeProviderConfig: (engineId: string, body: ProviderConfigWriteRequest) =>
    request<ProviderConfigApplyResult>("PUT", `/api/engines/${q(engineId)}/config`, body satisfies ProviderConfigWriteRequest),
  /** Removes every managed key from a supported profile, keeping comments and unknown fields. */
  resetProviderConfig: (engineId: string, body: ProviderConfigResetRequest) =>
    request<ProviderConfigApplyResult>("POST", `/api/engines/${q(engineId)}/config/reset`, body satisfies ProviderConfigResetRequest),
  /** Restores the exact prior profile bytes Orbyn kept after the last write/reset; Person + local-only, stale generation refused. */
  restoreProviderConfig: (engineId: string, body: ProviderConfigRestoreRequest) =>
    request<ProviderConfigApplyResult>("POST", `/api/engines/${q(engineId)}/config/restore`, body satisfies ProviderConfigRestoreRequest),

  /** The persisted endpoint binding and saved credential names for one provider instance. */
  providerInstanceBinding: (id: string, signal?: AbortSignal) =>
    request<ProviderInstanceBinding>("GET", `/api/settings/provider-instances/${q(id)}/binding`, undefined, signal),
  /** Tests a connection with one empty GET and the shared readiness probe; sends no credential and no prompt. */
  testProviderInstance: (id: string) =>
    request<ConnectionTestResult>("POST", `/api/settings/provider-instances/${q(id)}/test`),
  /** Changes a connection's endpoint and explicitly binds every saved credential to it. */
  setProviderInstanceEndpoint: (id: string, body: ProviderInstanceEndpointRequest) =>
    request<ProviderInstanceBindingResult>("PUT", `/api/settings/provider-instances/${q(id)}/endpoint`, body satisfies ProviderInstanceEndpointRequest),
  /** Explicitly binds every saved credential to the connection's current endpoint without moving it. */
  rebindProviderInstance: (id: string, body: ProviderInstanceRebindRequest) =>
    request<ProviderInstanceBindingResult>("POST", `/api/settings/provider-instances/${q(id)}/rebind`, body satisfies ProviderInstanceRebindRequest),

  /** Behavior readback: saved account default, last turn's sent/confirmed values, offers and unavailable saved values. */
  providerBehavior: (engineId: string, query: { account?: string; project_id?: string; role?: string } = {}, signal?: AbortSignal) => {
    const search = new URLSearchParams();
    if (query.account) search.set("account", query.account);
    if (query.project_id) search.set("project_id", query.project_id);
    if (query.role) search.set("role", query.role);
    const qs = search.toString();
    return request<ProviderBehaviorView>("GET", `/api/engines/${q(engineId)}/behavior${qs ? `?${qs}` : ""}`, undefined, signal);
  },
  /** Saves the Orbyn-only account default for a connection; a stale generation is refused with 409 `model_generation_stale`. */
  setProviderBehavior: (engineId: string, body: SetProviderBehavior) =>
    request<BehaviorWriteResult>("PUT", `/api/engines/${q(engineId)}/behavior`, body satisfies SetProviderBehavior),
  /** Clears the Orbyn-only account default; the harness default applies again. */
  clearProviderBehavior: (engineId: string, account?: string) =>
    request<{ cleared: boolean }>("DELETE", `/api/engines/${q(engineId)}/behavior${account ? `?account=${q(account)}` : ""}`),

  /** One project's role default selections. */
  projectRoleDefaults: (projectId: string, signal?: AbortSignal) =>
    request<ProjectRoleDefaults>("GET", `/api/projects/${q(projectId)}/behavior/role-defaults`, undefined, signal),
  /** Saves one project role default selection; model/effort/options are validated against the provider's list. */
  setProjectRoleDefault: (projectId: string, role: string, body: SetRoleDefault) =>
    request<ProjectRoleDefaults>("PUT", `/api/projects/${q(projectId)}/behavior/role-defaults/${q(role)}`, body satisfies SetRoleDefault),
  /** Clears one project role default. */
  clearProjectRoleDefault: (projectId: string, role: string) =>
    request<ProjectRoleDefaults>("DELETE", `/api/projects/${q(projectId)}/behavior/role-defaults/${q(role)}`),

  /** The chosen executable for an engine or connection, with validation and the override path when one is saved. */
  providerExecutable: (engineId: string, signal?: AbortSignal) =>
    request<ProviderExecutableView>("GET", `/api/engines/${q(engineId)}/executable`, undefined, signal),
  /** Saves an executable override; accepts `expected_current` and refuses a changed override with 409 `executable_conflict`. */
  setProviderExecutable: (engineId: string, body: ProviderExecutableRequest) =>
    request<ProviderExecutableView>("PUT", `/api/engines/${q(engineId)}/executable`, body satisfies ProviderExecutableRequest),
  /** Clears the override, falling back to the base override, instance program or product default. */
  clearProviderExecutable: (engineId: string) =>
    request<ProviderExecutableView>("DELETE", `/api/engines/${q(engineId)}/executable`),

  gateHistory: (signal?: AbortSignal) =>
    request<GateHistorySummary>("GET", "/api/gate/history", undefined, signal),

  /** Option B per-instance browser sign-in status for Grok Build (Cursor). */
  getCursorAuthStatus: (instanceId?: string, signal?: AbortSignal) => {
    const trimmed = instanceId?.trim();
    const qs = trimmed ? `?instance_id=${q(trimmed)}` : "";
    return request<CursorAuthStatus>("GET", `/api/settings/cursor-auth${qs}`, undefined, signal);
  },
  /** Starts an Option B per-instance browser sign-in flow for Grok Build (Cursor). */
  startCursorBrowserLogin: (body: CursorAuthLoginRequest = {}) =>
    request<CursorAuthLoginStart>("POST", "/api/settings/cursor-auth/login", body),
  /** Signs out a Grok Build (Cursor) instance and stops any active threads on it. */
  logoutCursorAuth: (instanceId?: string) => {
    const trimmed = instanceId?.trim();
    const qs = trimmed ? `?instance_id=${q(trimmed)}` : "";
    return request<CursorAuthLogoutResponse>("POST", `/api/settings/cursor-auth/logout${qs}`);
  },
  /** Cancels an in-progress Grok Build (Cursor) browser sign-in flow. */
  cancelCursorAuth: (instanceId?: string) => {
    const trimmed = instanceId?.trim();
    const qs = trimmed ? `?instance_id=${q(trimmed)}` : "";
    return request<CursorAuthCancelResponse>("POST", `/api/settings/cursor-auth/cancel${qs}`);
  },
};
