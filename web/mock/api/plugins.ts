import type {
  AppConsentDecision,
  AppConsentGrant,
  ComputerHistoryEntry,
  ComputerMode,
  ComputerStatus,
  ComputerUseConfig,
  PluginDescriptor,
  PluginsOverview,
  SystemPermissionStatus,
  VoiceConfig,
  VoiceEngineKind,
  VoiceInputMode,
} from "../../src/api/types.ts";
import { validateVoiceHotkey } from "../../src/features/voice/api/voiceHotkey.ts";
import { consentDemoGrants, consentDemoHistory, defaultRunningApps } from "./consentDemo.ts";
import { err, type MockResponse } from "./types.ts";
import {
  createVoicePluginMock,
  defaultVoiceConfig,
  isLiveTalkerProvider,
  type VoiceStreamFrame,
} from "./voicePlugin.ts";

export type { VoiceStreamFrame };

const PROTECTED_APP_MARKERS = [
  "com.apple.keychainaccess", "keychainaccess", "com.apple.passwords",
  "com.apple.securityagent", "securityagent", "com.apple.coreservicesuiagent",
  "coreservicesuiagent", "consent.exe", "credentialuibroker.exe",
  "com.agilebits.onepassword", "1password", "com.bitwarden.desktop",
  "bitwarden", "org.keepassxc.keepassxc", "keepassxc",
  "com.dashlane", "dashlane", "com.lastpass", "lastpass",
] as const;

const COMPUTER_MODES = new Set<ComputerMode>(["off", "guide_only", "controlled"]);
const PERMISSION_PANES = new Set(["accessibility", "screen_recording", "microphone"]);
const VOICE_ENGINES = new Set<VoiceEngineKind>(["builtin_sherpa", "os_native"]);
const VOICE_MODES = new Set<VoiceInputMode>(["dictation", "push_to_talk", "continuous"]);
const CONSENT_DECISIONS = new Set<AppConsentDecision>(["allow_once", "always_allow", "deny"]);
const MAX_ICON_DATA_URL_BYTES = 32_768;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isProtectedComputerApp(value: string): boolean {
  const lower = value.trim().replace(/[/\\]+$/, "").trim().toLowerCase();
  if (!lower) return false;
  const compact = lower.replace(/\s+/g, "").replace(/[/\\]+$/, "");
  const leaf = (compact.split(/[/\\]/).pop() ?? compact).replace(/\.app$/, "");
  return (
    leaf === "passwords" ||
    PROTECTED_APP_MARKERS.some(
      (marker) => lower.includes(marker) || compact.includes(marker) || leaf === marker,
    )
  );
}

function defaultComputerUse(): ComputerUseConfig {
  return { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true };
}

function defaultHistory(): ComputerHistoryEntry[] {
  return [
    {
      id: "ch-1",
      timestamp: "2026-12-01T10:15:00Z",
      actor: "agent",
      app_id: "com.apple.Safari",
      action: "click",
      target: "Safari · Submit button",
      decision: "always_allow",
      thread_id: "t-done",
    },
    {
      id: "ch-2",
      timestamp: "2026-12-01T10:12:00Z",
      actor: "agent",
      app_id: "com.apple.TextEdit",
      action: "type",
      target: "TextEdit · Notes draft",
      decision: "allow_once",
      thread_id: "t-approval",
    },
  ];
}

const BUILTIN_PLUGINS: readonly [id: string, name: string, description: string, fallback: boolean][] = [
  ["streaming_voice", "Streaming Voice", "Speech-to-Chief-of-Staff capture from built-in or OS-native engines.", true],
  ["snap_shot", "Point and Chat", "Click a window or drag around an area. Your selection goes into a draft.", true],
  ["browser", "Browser & Page Checks", "Governed browser profiles, CDP inspection, and page checks.", true],
  ["sem", "Semantic Code (sem)", "Structural code entity search, semantic diffs, and impact analysis.", true],
  ["code_mode", "Code Mode (PTC)", "Programmatic tool calling script execution sandbox.", false],
  ["devices", "Devices & Simulators", "iOS Simulator and Android emulator automation and previews.", true],
];

const BETA_PLUGINS: readonly [id: string, name: string, description: string, fallback: boolean][] = [
  ["computer_use", "Computer Use", "Screen observation, click-through guidance overlays, and consented desktop actions.", false],
  ["labs", "Labs", "Experimental opt-in capabilities and preview workflows.", false],
];

const INSTALLED_PLUGINS: readonly [
  id: string,
  name: string,
  description: string,
  source: string,
  badge: string,
  route: string,
  fallback: boolean,
][] = [
  ["mcp:github", "GitHub", "External MCP server configured in Claude.", "mcp", "MCP", "#/plugins/mcp", true],
  ["mcp:postgres-dev", "postgres-dev", "External MCP server configured in Codex.", "mcp", "MCP", "#/plugins/mcp", false],
  ["connector:linear", "Linear", "Linear issue tracker connector.", "connector", "Connector", "#/plugins/connectors", true],
  ["connector:openbot-agui", "OpenBot AG-UI", "OpenBot AG-UI protocol connector.", "connector", "Connector", "#/plugins/connectors", true],
  ["antigravity:orbyn-skills", "orbyn-skills", "Antigravity plugin orbyn-skills.", "antigravity", "Antigravity", "#/skills", true],
  ["claude:vercel-plugin", "vercel-plugin", "Claude plugin vercel-plugin.", "claude", "Claude", "#/skills", true],
];

function defaultCatalog(
  computerUse: ComputerUseConfig,
  voice: VoiceConfig,
  overrides: Map<string, boolean>,
): PluginDescriptor[] {
  const enabledOf = (id: string, fallback: boolean) =>
    id === "streaming_voice"
      ? voice.enabled
      : id === "computer_use"
        ? computerUse.enabled
        : (overrides.get(id) ?? fallback);

  return [
    ...BUILTIN_PLUGINS.map(([id, name, description, fallback]): PluginDescriptor => ({
      id,
      name,
      description,
      group: "builtin",
      beta: false,
      enabled: enabledOf(id, fallback),
      always_enableable: true,
      configurable: true,
      source: "builtin",
      status_badge: "Built-in",
      settings_route: `#/plugins/${id}`,
    })),
    ...BETA_PLUGINS.map(([id, name, description, fallback]): PluginDescriptor => ({
      id,
      name,
      description,
      group: "beta",
      beta: true,
      enabled: enabledOf(id, fallback),
      always_enableable: true,
      configurable: true,
      source: "builtin",
      status_badge: "Beta",
      settings_route: `#/plugins/${id}`,
    })),
    ...INSTALLED_PLUGINS.map(([id, name, description, source, status_badge, settings_route, fallback]): PluginDescriptor => ({
      id,
      name,
      description,
      group: "installed",
      beta: false,
      enabled: enabledOf(id, fallback),
      always_enableable: true,
      configurable: false,
      source,
      status_badge,
      settings_route,
    })),
  ];
}

function normalizeComputerConfig(next: ComputerUseConfig): ComputerUseConfig {
  if (!next.enabled) return { ...next, mode: "off" };
  if (next.mode === "off") return { ...next, mode: "guide_only" };
  return next;
}

function defaultPermissions(): SystemPermissionStatus {
  return {
    accessibility: false,
    screen_recording: false,
    microphone: false,
    platform: "macos",
    detail: "OS permission status is queried by the desktop shell.",
  };
}

export function createPluginsMock() {
  let computerUse: ComputerUseConfig = defaultComputerUse();
  let voice: VoiceConfig = defaultVoiceConfig();
  let overrides = new Map<string, boolean>();
  let pluginConfigs = new Map<string, Record<string, unknown>>();
  let grants = new Map<string, AppConsentGrant>();
  let history: ComputerHistoryEntry[] = defaultHistory();
  let permissions: SystemPermissionStatus = defaultPermissions();
  let stampCounter = 0;
  let overviewError: string | null = null;
  const voiceRuntime = createVoicePluginMock(
    () => voice,
    () => computerUse.enabled && computerUse.mode !== "off",
  );

  const nextUpdatedAt = () =>
    new Date(Date.UTC(2026, 11, 16, 12, 0, ++stampCounter)).toISOString();

  function seedConsentDemo(): void {
    computerUse = {
      enabled: true,
      mode: "controlled",
      pointer_pause: true,
      double_esc_abort: true,
    };
    grants = new Map(consentDemoGrants().map((grant) => [grant.app_id, structuredClone(grant)]));
    history = consentDemoHistory();
  }

  function reset(): void {
    computerUse = defaultComputerUse();
    voice = defaultVoiceConfig();
    overrides = new Map();
    pluginConfigs = new Map();
    grants = new Map();
    history = defaultHistory();
    permissions = defaultPermissions();
    stampCounter = 0;
    overviewError = null;
    voiceRuntime.reset();
  }

  function overviewBody(): PluginsOverview {
    return {
      plugins: defaultCatalog(computerUse, voice, overrides),
      computer_use: structuredClone(computerUse),
      voice: structuredClone(voice),
    };
  }

  function sortedGrants(): AppConsentGrant[] {
    return [...grants.values()]
      .sort(
        (a, b) =>
          a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" }) ||
          a.app_id.localeCompare(b.app_id),
      )
      .map((grant) => structuredClone(grant));
  }

  function handleToggle(id: string, body: unknown): MockResponse {
    if (!isRecord(body) || typeof body.enabled !== "boolean") {
      return err(400, "invalid_input", "enabled must be a boolean.");
    }
    const rawConfig = body.config;
    if (rawConfig !== undefined && rawConfig !== null && !isRecord(rawConfig)) {
      return err(400, "invalid_input", "Plugin config must be a JSON object.");
    }
    const configObj = rawConfig ?? undefined;

    const current = defaultCatalog(computerUse, voice, overrides).find((p) => p.id === id);
    if (!current) {
      return err(404, "not_found", `Unknown plugin: ${id}`);
    }

    if (id === "computer_use") {
      const next: ComputerUseConfig = { ...computerUse, enabled: body.enabled };
      if (configObj) {
        if (configObj.mode !== undefined) {
          if (typeof configObj.mode !== "string" || !COMPUTER_MODES.has(configObj.mode as ComputerMode)) {
            return err(400, "invalid_input", "Invalid computer_use mode.");
          }
          next.mode = configObj.mode as ComputerMode;
        }
        if (configObj.pointer_pause !== undefined) {
          if (typeof configObj.pointer_pause !== "boolean") {
            return err(400, "invalid_input", "computer_use.pointer_pause must be a boolean.");
          }
          next.pointer_pause = configObj.pointer_pause;
        }
        if (configObj.double_esc_abort !== undefined) {
          if (typeof configObj.double_esc_abort !== "boolean") {
            return err(400, "invalid_input", "computer_use.double_esc_abort must be a boolean.");
          }
          next.double_esc_abort = configObj.double_esc_abort;
        }
      }
      computerUse = normalizeComputerConfig(next);
      return {
        status: 200,
        body: { ...current, enabled: computerUse.enabled, always_enableable: true },
      };
    }

    if (id === "streaming_voice") {
      const next: VoiceConfig = { ...voice, enabled: body.enabled };
      if (configObj) {
        if (configObj.engine !== undefined) {
          if (typeof configObj.engine !== "string" || !VOICE_ENGINES.has(configObj.engine as VoiceEngineKind)) {
            return err(400, "invalid_input", "Invalid voice engine.");
          }
          next.engine = configObj.engine as VoiceEngineKind;
        }
        if (configObj.hotkey !== undefined) {
          if (typeof configObj.hotkey !== "string") {
            return err(400, "invalid_input", "voice.hotkey must be a string.");
          }
          next.hotkey = configObj.hotkey;
        }
        if (configObj.floating_pill !== undefined) {
          if (typeof configObj.floating_pill !== "boolean") {
            return err(400, "invalid_input", "voice.floating_pill must be a boolean.");
          }
          next.floating_pill = configObj.floating_pill;
        }
        if (configObj.tts_replies !== undefined) {
          if (typeof configObj.tts_replies !== "boolean") {
            return err(400, "invalid_input", "voice.tts_replies must be a boolean.");
          }
          next.tts_replies = configObj.tts_replies;
        }
        if (configObj.include_active_window_default !== undefined) {
          if (typeof configObj.include_active_window_default !== "boolean") {
            return err(400, "invalid_input", "voice.include_active_window_default must be a boolean.");
          }
          next.include_active_window_default = configObj.include_active_window_default;
        }
        if (configObj.mode !== undefined) {
          if (typeof configObj.mode !== "string" || !VOICE_MODES.has(configObj.mode as VoiceInputMode)) {
            return err(400, "invalid_input", "Invalid voice mode.");
          }
          next.mode = configObj.mode as VoiceInputMode;
        }
        if (configObj.live_provider !== undefined) {
          if (!isLiveTalkerProvider(configObj.live_provider)) return err(400, "invalid_input", "Invalid live_provider.");
          next.live_provider = configObj.live_provider;
        }
      }
      const trimmedHotkey = next.hotkey.trim();
      const hotkeyError = validateVoiceHotkey(trimmedHotkey);
      if (hotkeyError) {
        return err(400, "invalid_input", hotkeyError);
      }
      voice = { ...next, hotkey: trimmedHotkey };
      return {
        status: 200,
        body: { ...current, enabled: voice.enabled, always_enableable: true },
      };
    }

    overrides.set(id, body.enabled);
    if (configObj) {
      pluginConfigs.set(id, { ...(pluginConfigs.get(id) ?? {}), ...configObj });
    }
    return {
      status: 200,
      body: { ...current, enabled: body.enabled, always_enableable: true },
    };
  }

  function handleComputerConfigPut(body: unknown): MockResponse {
    if (
      !isRecord(body) ||
      typeof body.enabled !== "boolean" ||
      typeof body.mode !== "string" ||
      !COMPUTER_MODES.has(body.mode as ComputerMode) ||
      typeof body.pointer_pause !== "boolean" ||
      typeof body.double_esc_abort !== "boolean"
    ) {
      return err(400, "invalid_input", "Invalid Computer Use configuration.");
    }
    computerUse = normalizeComputerConfig({
      enabled: body.enabled,
      mode: body.mode as ComputerMode,
      pointer_pause: body.pointer_pause,
      double_esc_abort: body.double_esc_abort,
    });
    return { status: 200, body: structuredClone(computerUse) };
  }

  function handleUpsertGrant(body: unknown): MockResponse {
    if (!isRecord(body)) {
      return err(400, "invalid_input", "Invalid app consent grant payload.");
    }
    const appId = typeof body.app_id === "string" ? body.app_id.trim() : "";
    const bundleOrAumid = typeof body.bundle_or_aumid === "string" ? body.bundle_or_aumid.trim() : "";
    const displayName = typeof body.display_name === "string" ? body.display_name.trim() : "";
    if (!appId || !bundleOrAumid || !displayName) {
      return err(400, "invalid_input", "app_id, bundle_or_aumid, and display_name must not be empty.");
    }
    if (
      isProtectedComputerApp(appId) ||
      isProtectedComputerApp(bundleOrAumid) ||
      isProtectedComputerApp(displayName)
    ) {
      return err(
        400,
        "invalid_input",
        "Computer Use consent grants are blocked for protected password, keychain, and authentication apps.",
      );
    }
    if (typeof body.decision !== "string" || !CONSENT_DECISIONS.has(body.decision as AppConsentDecision)) {
      return err(400, "invalid_input", "decision must be allow_once, always_allow, or deny.");
    }
    let iconDataUrl: string | undefined;
    if (body.icon_data_url !== undefined && body.icon_data_url !== null) {
      if (
        typeof body.icon_data_url !== "string" ||
        !body.icon_data_url.startsWith("data:image/") ||
        body.icon_data_url.length > MAX_ICON_DATA_URL_BYTES
      ) {
        return err(
          400,
          "invalid_input",
          "icon_data_url must start with 'data:image/' and be at most 32768 bytes.",
        );
      }
      iconDataUrl = body.icon_data_url;
    }
    const grant: AppConsentGrant = {
      app_id: appId,
      bundle_or_aumid: bundleOrAumid,
      display_name: displayName,
      ...(iconDataUrl !== undefined ? { icon_data_url: iconDataUrl } : {}),
      decision: body.decision as AppConsentDecision,
      updated_at: nextUpdatedAt(),
    };
    grants.set(appId, grant);
    return { status: 200, body: structuredClone(grant) };
  }

  function handleVoiceConfigPut(body: unknown): MockResponse {
    if (
      !isRecord(body) ||
      typeof body.enabled !== "boolean" ||
      typeof body.engine !== "string" ||
      !VOICE_ENGINES.has(body.engine as VoiceEngineKind) ||
      typeof body.hotkey !== "string" ||
      typeof body.floating_pill !== "boolean" ||
      typeof body.tts_replies !== "boolean" ||
      typeof body.include_active_window_default !== "boolean"
    ) {
      return err(400, "invalid_input", "Invalid Streaming Voice configuration.");
    }
    const hotkey = body.hotkey.trim();
    const hotkeyError = validateVoiceHotkey(hotkey);
    if (hotkeyError) {
      return err(400, "invalid_input", hotkeyError);
    }
    if (
      body.mode !== undefined &&
      (typeof body.mode !== "string" || !VOICE_MODES.has(body.mode as VoiceInputMode))
    ) {
      return err(400, "invalid_input", "Invalid Streaming Voice mode.");
    }
    if (body.live_provider !== undefined && !isLiveTalkerProvider(body.live_provider)) {
      return err(400, "invalid_input", "Invalid Streaming Voice live_provider.");
    }
    const routingMode =
      body.routing_mode === "chief_chat" || body.routing_mode === "fast_companion" || body.routing_mode === "direct_thread"
        ? body.routing_mode
        : body.routing_mode === undefined ? undefined : null;
    if (routingMode === null) return err(400, "invalid_input", "Invalid Streaming Voice routing_mode.");
    const fastModel = typeof body.fast_talker_model === "string" && body.fast_talker_model.trim() ? body.fast_talker_model.trim() : undefined;
    if (fastModel && (fastModel.length > 128 || fastModel.includes("..") || !/^(?:models\/)?[A-Za-z0-9._:-]+$/.test(fastModel))) {
      return err(400, "invalid_input", "Invalid Streaming Voice fast_talker_model.");
    }
    voice = {
      enabled: body.enabled,
      engine: body.engine as VoiceEngineKind,
      hotkey,
      floating_pill: body.floating_pill,
      tts_replies: body.tts_replies,
      include_active_window_default: body.include_active_window_default,
      mode: (body.mode as VoiceInputMode | undefined) ?? voice.mode,
      live_provider: isLiveTalkerProvider(body.live_provider) ? body.live_provider : voice.live_provider,
      ...(routingMode ? { routing_mode: routingMode } : {}),
      ...(fastModel ? { fast_talker_model: fastModel } : {}),
    };
    return { status: 200, body: structuredClone(voice) };
  }

  function handle(method: string, path: string, query: URLSearchParams, body: unknown): MockResponse | null {
    const seg = path.split("/").filter(Boolean).map(decodeURIComponent);
    if (seg[0] !== "api") return null;

    if (seg[1] === "plugins") {
      if (method === "GET" && seg.length === 2) {
        if (overviewError) return err(500, "plugins_unavailable", overviewError);
        return { status: 200, body: overviewBody() };
      }
      if (method === "PUT" && seg.length === 3 && seg[2]) {
        return handleToggle(seg[2], body);
      }
      return null;
    }

    if (seg[1] === "computer") {
      if (method === "GET" && seg.length === 2) {
        const status: ComputerStatus = {
          desktop_control: true,
          desktop_path: "/Applications/Orbyn.app",
          desktop_version: "0.1.0",
          browser_control: true,
          browser_path: null,
          problem: null,
        };
        return { status: 200, body: status };
      }
      if (seg[2] === "config" && seg.length === 3) {
        if (method === "GET") return { status: 200, body: structuredClone(computerUse) };
        if (method === "PUT") return handleComputerConfigPut(body);
      }
      if (method === "GET" && seg[2] === "apps" && seg.length === 3) {
        return { status: 200, body: defaultRunningApps() };
      }
      if (method === "GET" && seg[2] === "permissions" && seg.length === 3) {
        return { status: 200, body: structuredClone(permissions) };
      }
      if (method === "POST" && seg[2] === "permissions" && seg[3] === "open" && seg.length === 4) {
        const pane = isRecord(body) && typeof body.pane === "string" ? body.pane : "";
        if (!PERMISSION_PANES.has(pane)) {
          return err(400, "invalid_input", "Invalid permission pane.");
        }
        return { status: 200, body: { ok: true, pane } };
      }
      if (method === "POST" && seg[2] === "helper" && seg[3] === "restart" && seg.length === 4) {
        if (permissions.helper_installed !== true) {
          return err(422, "helper_unavailable", "Orbyn Computer Use.app helper is not installed.");
        }
        permissions = { ...permissions, helper_running: true };
        return {
          status: 200,
          body: {
            installed: true, staged: true, running: true, pid: 4242,
            bundle_id: permissions.helper_bundle_id ?? null,
            bundle_path: permissions.helper_bundle_path ?? null,
            ad_hoc_signed: permissions.ad_hoc_signed ?? null,
          },
        };
      }
      if (seg[2] === "grants") {
        if (method === "GET" && seg.length === 3) {
          return { status: 200, body: sortedGrants() };
        }
        if (method === "PUT" && seg.length === 3) {
          return handleUpsertGrant(body);
        }
        if (method === "DELETE" && seg.length === 4 && seg[3]) {
          const deleted = grants.delete(seg[3]);
          return { status: 200, body: { deleted } };
        }
      }
      if (method === "GET" && seg[2] === "history" && seg.length === 3) {
        const threadFilter = query.get("thread_id")?.trim() ?? "";
        const limitRaw = query.get("limit");
        const parsedLimit = limitRaw === null ? 100 : Number(limitRaw);
        const limit = Number.isFinite(parsedLimit) && parsedLimit >= 0 ? Math.trunc(parsedLimit) : 100;
        const filtered = history
          .filter((entry) => !threadFilter || entry.thread_id === threadFilter)
          .slice(0, limit);
        return { status: 200, body: structuredClone(filtered) };
      }
      return null;
    }

    if (seg[1] === "voice") {
      if (method === "PUT" && seg[2] === "config" && seg[3] === "chief") return handleVoiceConfigPut(body);
      if (seg[2] === "config" && seg.length === 3) {
        if (method === "GET") return { status: 200, body: structuredClone(voice) };
        if (method === "PUT") return handleVoiceConfigPut(body);
      }
      return voiceRuntime.handleRoute(method, seg, body);
    }

    return null;
  }

  return {
    reset,
    setOverviewError(message: string | null) {
      overviewError = message;
    },
    handle,
    subscribeVoice: voiceRuntime.subscribeVoice,
    voiceSnapshot: voiceRuntime.voiceSnapshot,
    liveSnapshot: voiceRuntime.liveSnapshot,
    subscribeLiveVoice: voiceRuntime.subscribeLiveVoice,
    emitLiveVoiceEvent: voiceRuntime.emitLiveVoiceEvent,
    seedConsentDemo,
    emitVoiceTranscript: voiceRuntime.emitVoiceTranscript,
    emitVoiceStatus: voiceRuntime.emitVoiceStatus,
    setPermissions(next: Partial<SystemPermissionStatus>) {
      permissions = { ...permissions, ...next };
    },
    setHistory(entries: ComputerHistoryEntry[]) {
      history = structuredClone(entries);
    },
  };
}
