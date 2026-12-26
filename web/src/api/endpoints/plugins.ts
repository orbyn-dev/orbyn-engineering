import { request } from "./transport.ts";
import type {
  AppConsentGrant,
  BrowserProfile,
  ComputerHelperRestartResult,
  ComputerHistoryEntry,
  ComputerPermissionPane,
  ComputerStatus,
  ComputerUseConfig,
  PluginDescriptor,
  PluginsOverview,
  PluginToggleRequest,
  RunningDesktopApp,
  SystemPermissionStatus,
  UpsertAppConsentGrantRequest,
  VoiceConfig,
  VoiceStatus,
} from "../types";

const q = encodeURIComponent;

/** Lists named browser profiles managed by the service. */
export function listBrowserProfiles(signal?: AbortSignal) {
  return request<BrowserProfile[]>("GET", "/api/browser-profiles", undefined, signal);
}

export const pluginEndpoints = {
  /** Built-in, beta, and installed plugin catalog plus Computer Use and Streaming Voice configs. */
  pluginsOverview: (signal?: AbortSignal) =>
    request<PluginsOverview>("GET", "/api/plugins", undefined, signal),

  /** Enables or disables a plugin and optionally updates its plugin-specific config. */
  togglePlugin: (id: string, body: PluginToggleRequest) =>
    request<PluginDescriptor>("PUT", `/api/plugins/${q(id)}`, body),

  /** Desktop and browser automation capability status. */
  computerStatus: (signal?: AbortSignal) =>
    request<ComputerStatus>("GET", "/api/computer", undefined, signal),

  /** Current Computer Use configuration (decoupled from Streaming Voice). */
  computerConfig: (signal?: AbortSignal) =>
    request<ComputerUseConfig>("GET", "/api/computer/config", undefined, signal),

  /** Normalizes and persists the Computer Use configuration. */
  updateComputerConfig: (body: ComputerUseConfig) =>
    request<ComputerUseConfig>("PUT", "/api/computer/config", body),

  /** OS permission capability status reported by the service. */
  computerPermissions: (signal?: AbortSignal) =>
    request<SystemPermissionStatus>("GET", "/api/computer/permissions", undefined, signal),

  /** Opens an OS privacy settings pane through the privileged Computer Use helper. */
  openComputerPermissionPane: async (
    pane: ComputerPermissionPane,
  ): Promise<{ opened: boolean; ok?: boolean; pane?: ComputerPermissionPane }> => {
    const res = await request<{
      opened?: boolean;
      ok?: boolean;
      pane?: ComputerPermissionPane;
    }>("POST", "/api/computer/permissions/open", { pane });
    return { ...res, opened: res.opened ?? res.ok === true };
  },

  /** Restarts the privileged Computer Use helper and re-syncs safety from persisted config. */
  restartComputerHelper: () =>
    request<ComputerHelperRestartResult>("POST", "/api/computer/helper/restart", {}),

  /** Lists running non-protected desktop apps for the per-app consent picker. */
  listComputerApps: (signal?: AbortSignal) =>
    request<RunningDesktopApp[]>("GET", "/api/computer/apps", undefined, signal),

  /** Lists all Computer Use per-app consent grants. */
  listComputerGrants: (signal?: AbortSignal) =>
    request<AppConsentGrant[]>("GET", "/api/computer/grants", undefined, signal),

  /** Creates or updates one Computer Use per-app consent grant. */
  upsertComputerGrant: (body: UpsertAppConsentGrantRequest) =>
    request<AppConsentGrant>("PUT", "/api/computer/grants", body),

  /** Deletes a Computer Use per-app consent grant by `app_id`. */
  deleteComputerGrant: (appId: string) =>
    request<{ deleted: boolean }>("DELETE", `/api/computer/grants/${q(appId)}`),

  /** Lists audited `computer.act` history entries with optional thread/limit filters. */
  listComputerHistory: (params?: { thread_id?: string; limit?: number }, signal?: AbortSignal) => {
    const qs = new URLSearchParams();
    const threadId = params?.thread_id?.trim();
    if (threadId) qs.set("thread_id", threadId);
    if (params?.limit !== undefined && Number.isFinite(params.limit)) {
      qs.set("limit", String(Math.max(0, Math.trunc(params.limit))));
    }
    const encoded = qs.toString();
    return request<ComputerHistoryEntry[]>(
      "GET",
      encoded ? `/api/computer/history?${encoded}` : "/api/computer/history",
      undefined,
      signal,
    );
  },

  /** Current Streaming Voice configuration (decoupled from Computer Use). */
  voiceConfig: (signal?: AbortSignal) =>
    request<VoiceConfig>("GET", "/api/voice/config", undefined, signal),

  /** Validates and persists the Streaming Voice configuration. */
  updateVoiceConfig: (body: VoiceConfig) =>
    // Older services may ignore the enum on the legacy route and save a fallback.
    request<VoiceConfig>("PUT", body.routing_mode === "chief_chat" ? "/api/voice/config/chief" : "/api/voice/config", body),

  /** Current Streaming Voice readiness and model status. */
  voiceStatus: (signal?: AbortSignal) =>
    request<VoiceStatus>("GET", "/api/voice/status", undefined, signal),
};
