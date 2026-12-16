// Antigravity (agy 1.5.x) ACP protocol rules: wire modes, permission disposition, ask_question
// and interaction_* forms, security warnings, MCP eagerness/toolSummary, subagents, and steering.

import { readdir, readFile } from "node:fs/promises";
import { join, resolve as resolvePath } from "node:path";

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const text = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);

export const ANTIGRAVITY_STRIPPED_ENV = Object.freeze([
  "GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS",
  "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_LOCATION", "GOOGLE_CLOUD_QUOTA_PROJECT",
  "GOOGLE_GENAI_USE_VERTEXAI", "GCLOUD_PROJECT", "CLOUDSDK_CORE_PROJECT",
  "AGY_ACP_CCPA_PROJECT", "AGY_ACP_ENABLE_OAUTH", "GEMINI_HOME",
  "AGY_ACP_FORCE_FILE_STORAGE", "AGY_CLI_DISABLE_AUTO_UPDATE", "BROWSER",
  "PYTHONUNBUFFERED", "ELECTRON_RUN_AS_NODE", "CHROME_CRASHPAD_PIPE_NAME",
]);
export const ANTIGRAVITY_DEFAULT_ENV = Object.freeze({ AGY_CLI_DISABLE_AUTO_UPDATE: "true" });
export const ANTIGRAVITY_CLIENT_CAPABILITIES = Object.freeze({
  fs: Object.freeze({ readTextFile: false, writeTextFile: false }),
  terminal: false,
});

const PROMPT_STEERING_RELEASE = [1, 5, 0];
const EAGER_MCP_SERVERS_RELEASE = [1, 5, 26];
const WARNING_TEXT_LIMIT = 512;
const QUESTION_TEXT_LIMIT = 8_000;

export const ANTIGRAVITY_COMMAND_INPUT_KEYS = Object.freeze(["CommandLine", "command_line", "commandLine", "command"]);
export const ANTIGRAVITY_COMMAND_OUTPUT_KEYS = Object.freeze(["commandLine", "command_line"]);
export const ANTIGRAVITY_EDIT_PATH_KEYS = Object.freeze(["TargetFile", "target_file", "AbsolutePath", "absolute_path", "Path", "filePath", "file_path", "path", "destination"]);
export const ANTIGRAVITY_READ_PATH_KEYS = Object.freeze(["AbsolutePath", "absolute_path", "Path", "File", "DirectoryPath", "filePath", "file_path", "path"]);

const firstNonBlankString = (record, keys) => {
  if (!isRecord(record)) return undefined;
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string" && value.trim().length > 0) return value;
  }
  return undefined;
};

const boundText = (value, limit) => {
  if (typeof value !== "string" || value.length <= limit) return value;
  return `${value.slice(0, limit - 3).replace(/[\uD800-\uDBFF]$/u, "")}...`;
};

export function parseAntigravityVersion(version) {
  if (typeof version !== "string") return undefined;
  const match = /^(?:v|agy_acp_server_)?(\d+)\.(\d+)\.(\d+)/.exec(version.trim());
  return match === null ? undefined : [Number(match[1]), Number(match[2]), Number(match[3])];
}

export function compareAntigravityVersions(left, right) {
  for (let i = 0; i < 3; i++) {
    const diff = (left[i] ?? 0) - (right[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

export const antigravitySteersWithPrompt = (initResult) => {
  const parsed = parseAntigravityVersion(initResult?.agentInfo?.version);
  return parsed !== undefined && compareAntigravityVersions(parsed, PROMPT_STEERING_RELEASE) >= 0;
};

export const antigravityAppendsSystemPrompt = (initResult) =>
  initResult?.agentCapabilities?._meta?.antigravity?.systemPrompt?.append === true;

export function antigravitySessionMeta(initResult, options, mcpServers = []) {
  const version = parseAntigravityVersion(initResult?.agentInfo?.version);
  const append = typeof options?.systemPromptAppend === "string"
    ? options.systemPromptAppend
    : typeof options?.systemPrompt?.append === "string"
      ? options.systemPrompt.append
      : typeof options?.systemPrompt === "string" ? options.systemPrompt : undefined;
  const eager = Array.isArray(options?.eagerMcpServers)
    ? options.eagerMcpServers.filter((n) => typeof n === "string" && n.trim().length > 0)
    : Array.isArray(mcpServers)
      ? mcpServers.map((s) => s?.name).filter((n) => typeof n === "string" && n.trim().length > 0)
      : [];
  const antigravity = {
    ...(append !== undefined && antigravityAppendsSystemPrompt(initResult) ? { systemPrompt: { append } } : {}),
    ...(eager.length > 0 && version !== undefined && compareAntigravityVersions(version, EAGER_MCP_SERVERS_RELEASE) >= 0
      ? { eagerMcpServers: [...eager] } : {}),
  };
  return Object.keys(antigravity).length > 0 ? { antigravity } : undefined;
}

export function normalizeAntigravityLogicalMode(mode) {
  if (mode === "supervised" || mode === "default" || mode === "approval-required") return "supervised";
  if (mode === "auto_edits" || mode === "auto_edit" || mode === "auto-accept-edits") return "auto_edits";
  if (mode === "auto") return "auto";
  if (mode === "full_access" || mode === "yolo" || mode === "full-access") return "full_access";
  return undefined;
}

export function antigravitySessionMode(modeId, availableModes = []) {
  const normalized = normalizeAntigravityLogicalMode(modeId) ?? modeId;
  if (normalized === "auto") return Array.isArray(availableModes) && availableModes.includes("auto") ? "auto" : "default";
  return "default";
}

export function antigravityAdvertisedModes(setup) {
  const modeIds = new Set();
  for (const mode of Array.isArray(setup?.modes?.availableModes) ? setup.modes.availableModes : []) {
    const id = typeof mode === "string" ? mode : text(mode?.id);
    if (id !== undefined) modeIds.add(id);
  }
  for (const opt of Array.isArray(setup?.configOptions) ? setup.configOptions : []) {
    if (opt?.category !== "mode" || opt?.type !== "select" || !Array.isArray(opt.options)) continue;
    for (const choice of opt.options) {
      if (typeof choice?.value === "string") modeIds.add(choice.value);
      for (const nested of Array.isArray(choice?.options) ? choice.options : []) {
        if (typeof nested?.value === "string") modeIds.add(nested.value);
      }
    }
  }
  return modeIds.has("auto") ? ["supervised", "auto_edits", "auto", "full_access"] : ["supervised", "auto_edits", "full_access"];
}

const omitToolSummary = (record) => {
  if (!isRecord(record) || !("toolSummary" in record)) return record;
  const { toolSummary: _ignored, ...rest } = record;
  return rest;
};

const stripProxyArgumentsToolSummary = (record) => {
  let next = omitToolSummary(record);
  if (isRecord(next.arguments) && "toolSummary" in next.arguments) {
    next = { ...next, arguments: omitToolSummary(next.arguments) };
  }
  return next;
};

export function stripAntigravityToolSummary(value) {
  if (!isRecord(value)) return value;
  let next = stripProxyArgumentsToolSummary(value);
  if (isRecord(next.Arguments)) {
    const stripped = stripProxyArgumentsToolSummary(next.Arguments);
    if (stripped !== next.Arguments) next = { ...next, Arguments: stripped };
  }
  return next;
}

const ORBYN_MCP_TITLE = /^Run mcp_orbyn[_-]engineering_([A-Za-z0-9_]+)\??$/;
const PROXIED_MCP_TITLE = /^MCP Tool ([A-Za-z0-9_]+)\??$/;
const isOrbynServerName = (name) => name === "orbyn_engineering" || name === "orbyn-engineering";

export function isAntigravityOrbynMcpRequest(params, toolCall) {
  const call = toolCall ?? params?.toolCall;
  const title = (text(call?.title) ?? text(params?.title) ?? "").trim();
  const rawInput = stripAntigravityToolSummary(call?.rawInput);
  const proxied = PROXIED_MCP_TITLE.exec(title)?.[1];
  if (proxied !== undefined) {
    if (!isOrbynServerName(rawInput?.ServerName) || rawInput?.ToolName !== proxied) return false;
    if (proxied !== "call_mcp_tool") return true;
    const args = isRecord(rawInput?.Arguments) ? rawInput.Arguments : undefined;
    return typeof args?.name === "string" && args.name.trim().length > 0;
  }
  if (firstNonBlankString(rawInput, ANTIGRAVITY_COMMAND_INPUT_KEYS) !== undefined) return false;
  if (ORBYN_MCP_TITLE.test(title)) return true;
  const meta = call?._meta ?? call?.data?.meta;
  return isRecord(meta) && meta.is_mcp_tool_call === true && isOrbynServerName(rawInput?.ServerName);
}

const isWithinWriteRoots = (candidate, writeRoots) => {
  const resolved = resolvePath(candidate);
  return writeRoots.some((root) => {
    const base = resolvePath(root);
    return resolved === base || resolved.startsWith(`${base}/`) || resolved.startsWith(`${base}\\`);
  });
};

export function extractAntigravityCommand(toolCall) {
  return (
    firstNonBlankString(toolCall?.rawInput ?? toolCall?.data?.rawInput, ANTIGRAVITY_COMMAND_INPUT_KEYS) ??
    firstNonBlankString(toolCall?.rawOutput ?? toolCall?.data?.rawOutput, ANTIGRAVITY_COMMAND_OUTPUT_KEYS) ??
    text(toolCall?.command)
  );
}

export function extractAntigravityPaths(toolCall) {
  const paths = [];
  const add = (value) => { if (typeof value === "string" && value.trim().length > 0 && !paths.includes(value)) paths.push(value); };
  for (const loc of Array.isArray(toolCall?.locations) ? toolCall.locations : []) add(loc?.path);
  const rawInput = toolCall?.rawInput ?? toolCall?.data?.rawInput;
  const keys = toolCall?.kind === "read" ? ANTIGRAVITY_READ_PATH_KEYS : ANTIGRAVITY_EDIT_PATH_KEYS;
  if (isRecord(rawInput)) for (const key of keys) add(rawInput[key]);
  return paths;
}

export function antigravityPermissionDisposition(session, params, toolCall) {
  const logicalMode = session?.logicalMode ?? "supervised";
  const approvalPolicy = session?.options?.approvalPolicy;
  const mcpPermitted = approvalPolicy === undefined || approvalPolicy === "never";
  const kind = toolCall?.kind;
  const writeRoots = Array.isArray(session?.confinement?.writeRoots) ? session.confinement.writeRoots : [];
  if (writeRoots.length > 0 && (kind === "edit" || kind === "delete" || kind === "move")) {
    const paths = extractAntigravityPaths(toolCall);
    if (paths.length === 0 || !paths.every((path) => isWithinWriteRoots(path, writeRoots))) return "ask";
  }
  if (logicalMode === "full_access") {
    return /^(?:computer|browser|device)_/.test((text(toolCall?.title) ?? "").toLowerCase()) ? "ask" : "allow";
  }
  if (logicalMode === "auto_edits") {
    if (kind === "edit" || kind === "delete" || kind === "move") return "allow";
    if (mcpPermitted && isAntigravityOrbynMcpRequest(params, toolCall)) return "allow";
    return "ask";
  }
  if (logicalMode === "auto" && mcpPermitted && isAntigravityOrbynMcpRequest(params, toolCall)) return "allow";
  return "ask";
}

export function antigravitySecurityWarning(option) {
  const warning = isRecord(option?._meta) ? option._meta["agy.security.warning"] : undefined;
  if (!isRecord(warning)) return undefined;
  const raw = text(warning.message) ?? text(warning.title);
  return raw === undefined ? undefined : boundText(raw, WARNING_TEXT_LIMIT);
}

export function withAntigravityPermissionWarnings(params) {
  const rawOptions = Array.isArray(params?.options) ? params.options : [];
  let primaryWarning;
  let allowAlwaysWarning;
  const options = rawOptions.map((option) => {
    const warning = antigravitySecurityWarning(option);
    if (warning === undefined) return option;
    if (option?.kind === "allow_always" && allowAlwaysWarning === undefined) allowAlwaysWarning = warning;
    if (primaryWarning === undefined) primaryWarning = warning;
    return { ...option, securityWarning: warning };
  });
  const securityWarning = allowAlwaysWarning ?? primaryWarning;
  return { options, ...(securityWarning === undefined ? {} : { securityWarning }) };
}

export const isAntigravityUserInputRequest = (params, toolCall) => {
  const id = toolCall?.toolCallId ?? params?.toolCall?.toolCallId;
  return typeof id === "string" && id.startsWith("interaction_");
};

const questionLabel = (option) => boundText(text(option?.name) ?? option?.optionId ?? "", WARNING_TEXT_LIMIT);

export function extractAntigravityUserInputQuestion(params, toolCall) {
  if (!isAntigravityUserInputRequest(params, toolCall)) return undefined;
  const rawOptions = Array.isArray(params?.options) ? params.options : [];
  if (rawOptions.length === 0) return undefined;
  const ids = new Set();
  for (const option of rawOptions) {
    if (text(option?.optionId) === undefined || ids.has(option.optionId)) return undefined;
    ids.add(option.optionId);
  }
  const id = toolCall?.toolCallId ?? params.toolCall.toolCallId;
  const question = text(toolCall?.title) ?? text(params?.toolCall?.title) ?? "Choose an option.";
  return {
    id, header: "Question", question: boundText(question, QUESTION_TEXT_LIMIT),
    multiSelect: false, allowCustomAnswer: false,
    options: rawOptions.map((opt) => { const label = questionLabel(opt); return { value: opt.optionId, label, description: label }; }),
  };
}

export function makeAntigravityUserInputForm(params, toolCall) {
  const q = extractAntigravityUserInputQuestion(params, toolCall);
  if (q === undefined) return undefined;
  return {
    questions: [q],
    respond: (answers) => {
      const raw = isRecord(answers) ? (answers[q.id] ?? answers[q.question]) : undefined;
      const value = typeof raw === "string" ? raw : Array.isArray(raw) && typeof raw[0] === "string" ? raw[0] : undefined;
      if (value === undefined) return { outcome: { outcome: "cancelled" } };
      const exact = params.options.find((opt) => opt.optionId === value);
      if (exact) return { outcome: { outcome: "selected", optionId: exact.optionId } };
      const byLabel = params.options.filter((opt) => questionLabel(opt) === value);
      return byLabel.length === 1 ? { outcome: { outcome: "selected", optionId: byLabel[0].optionId } } : { outcome: { outcome: "cancelled" } };
    },
  };
}

const SUBAGENT_TITLES = new Set(["Running start_subagent", "Run start_subagent?", "Run start_subagent", "Running invoke_subagent", "Run invoke_subagent?", "Run invoke_subagent"]);
const SWARM_ADD_TITLES = new Set(["Running swarm", "Run swarm?", "Run swarm"]);

function parseSubagentLaunches(rawInput) {
  if (!isRecord(rawInput)) return undefined;
  if (Array.isArray(rawInput.Subagents) && rawInput.Subagents.length > 0) {
    const list = rawInput.Subagents.filter((s) => isRecord(s) && typeof s.Role === "string" && typeof s.Prompt === "string").map((s) => ({ role: s.Role, prompt: s.Prompt }));
    return list.length > 0 ? list : undefined;
  }
  if (typeof rawInput.Role === "string" && typeof rawInput.Prompt === "string") return [{ role: rawInput.Role, prompt: rawInput.Prompt }];
  if (typeof rawInput.action === "string" && rawInput.action.trim().toLowerCase() === "add") {
    const baseName = typeof rawInput.name === "string" ? rawInput.name.trim().replace(/^@/, "") : "";
    const brief = typeof rawInput.brief === "string" ? rawInput.brief.trim() : "";
    const tasks = Array.isArray(rawInput.tasks) ? rawInput.tasks.filter((t) => typeof t === "string") : [];
    const n = typeof rawInput.n === "number" && Number.isFinite(rawInput.n) ? Math.trunc(rawInput.n) : 0;
    const count = Math.min(Math.max(tasks.length, n, 1), 64);
    const roleSuffix = typeof rawInput.role === "string" && rawInput.role.trim() && rawInput.role !== "worker" ? ` (${rawInput.role.trim()})` : "";
    if (count === 1) {
      const task = tasks[0]?.trim() ?? "";
      return [{ role: baseName ? `@${baseName}${roleSuffix}` : `Swarm worker${roleSuffix}`, prompt: brief && task ? `${brief}\n\n${task}` : brief || task }];
    }
    return Array.from({ length: count }, (_, i) => {
      const task = tasks[i]?.trim() ?? "";
      return { role: baseName ? `@${baseName}-${i + 1}${roleSuffix}` : `Swarm worker ${i + 1}${roleSuffix}`, prompt: brief && task ? `${brief}\n\n${task}` : task || brief };
    });
  }
  return undefined;
}

export function normalizeAntigravityToolCall(toolCall) {
  if (!isRecord(toolCall)) return toolCall;
  const meta = isRecord(toolCall._meta) ? toolCall._meta : undefined;
  const title = text(toolCall.title);
  const isMcp = meta?.is_mcp_tool_call === true || title === undefined || ORBYN_MCP_TITLE.test(title) || /^Run mcp_/.test(title) || PROXIED_MCP_TITLE.test(title);
  let rawInput = isMcp && isRecord(toolCall.rawInput) ? stripAntigravityToolSummary(toolCall.rawInput) : toolCall.rawInput;
  const command = extractAntigravityCommand({ ...toolCall, rawInput });
  const kind = toolCall.kind ?? (command !== undefined ? "execute" : undefined);
  if (command !== undefined && isRecord(rawInput) && rawInput.command === undefined) rawInput = { ...rawInput, command };
  let locations = toolCall.locations;
  if ((!Array.isArray(locations) || locations.length === 0) && isRecord(rawInput)) {
    const path = firstNonBlankString(rawInput, kind === "read" ? ANTIGRAVITY_READ_PATH_KEYS : ANTIGRAVITY_EDIT_PATH_KEYS);
    if (path !== undefined) locations = [{ path }];
  }
  const exitCode = isRecord(toolCall.rawOutput) ? (toolCall.rawOutput.exitCode ?? toolCall.rawOutput.exit_code) : undefined;
  const status = kind === "execute" && toolCall.status === "completed" && typeof exitCode === "number" && exitCode !== 0 ? "failed" : toolCall.status;
  let nextMeta = meta;
  let nextTitle = toolCall.title;
  const action = isRecord(rawInput) && typeof rawInput.action === "string" ? rawInput.action.trim().toLowerCase() : undefined;
  if (!meta?.is_mcp_tool_call && (kind === undefined || kind === "other") && title !== undefined && (SUBAGENT_TITLES.has(title) || (SWARM_ADD_TITLES.has(title) && action === "add"))) {
    const launches = parseSubagentLaunches(rawInput);
    const label = launches ? launches.map((l) => l.role).join(", ") : title;
    const childSessionId = isRecord(toolCall.rawOutput) ? text(toolCall.rawOutput.conversation_id) : undefined;
    const model = isRecord(toolCall.rawOutput) ? text(toolCall.rawOutput.model) : isRecord(rawInput) ? text(rawInput.model) : undefined;
    const subKind = SWARM_ADD_TITLES.has(title) ? "swarm_add" : title.includes("start_subagent") ? "start_subagent" : "invoke_subagent";
    if (subKind === "swarm_add" && launches) {
      const name = typeof rawInput?.name === "string" ? rawInput.name.trim().replace(/^@/, "") : "";
      nextTitle = launches.length > 1
        ? (name ? `Add ${launches.length} swarm workers (@${name}-1..${launches.length})` : `Add ${launches.length} swarm workers`)
        : (name ? `Add swarm worker @${name}` : "Add swarm worker");
    }
    nextMeta = {
      ...nextMeta,
      toolName: subKind === "swarm_add" ? "subagent" : "invoke_subagent",
      ...(label ? { agentName: label } : {}),
      ...(model ? { model } : {}),
      antigravity: {
        ...(isRecord(nextMeta?.antigravity) ? nextMeta.antigravity : {}),
        ...(subKind === "swarm_add" ? { swarm: { tool: "swarm", action: "add" } } : {}),
        subagent: { kind: subKind, readOnly: true, ...(launches ? { launches } : {}), ...(label ? { label } : {}), ...(childSessionId ? { childSessionId } : {}), ...(model ? { model } : {}) },
      },
    };
  }
  return {
    ...toolCall,
    ...(kind !== undefined ? { kind } : {}),
    ...(status !== undefined ? { status } : {}),
    ...(command !== undefined ? { command } : {}),
    ...(rawInput !== undefined ? { rawInput } : {}),
    ...(locations !== undefined ? { locations } : {}),
    ...(nextTitle !== undefined ? { title: nextTitle } : {}),
    ...(nextMeta !== undefined ? { _meta: nextMeta } : {}),
  };
}

export function normalizeAntigravitySessionUpdate(session, update) {
  if (!isRecord(update) || (update.sessionUpdate !== "tool_call" && update.sessionUpdate !== "tool_call_update")) return update;
  const tracked = typeof update.toolCallId === "string" ? session?.tools?.get(update.toolCallId) : undefined;
  const merged = normalizeAntigravityToolCall({
    ...(tracked ?? {}), ...update,
    ...(update.title === undefined && tracked?.title !== undefined ? { title: tracked.title } : {}),
    ...(update._meta === undefined && tracked?._meta !== undefined ? { _meta: tracked._meta } : {}),
  });
  return {
    ...update,
    ...(merged.kind !== undefined ? { kind: merged.kind } : {}),
    ...(merged.status !== undefined ? { status: merged.status } : {}),
    ...(merged.command !== undefined ? { command: merged.command } : {}),
    ...(update.rawInput !== undefined ? { rawInput: merged.rawInput } : {}),
    ...(merged.locations !== undefined ? { locations: merged.locations } : {}),
    ...(update.title !== undefined || merged.title !== tracked?.title ? { title: merged.title } : {}),
    ...(merged._meta !== undefined ? { _meta: merged._meta } : {}),
  };
}

const PLUGIN_MANIFEST_PATHS = [[".antigravity-plugin", "plugin.json"], [".gemini-plugin", "plugin.json"], ["plugin.json"]];
const TERMINAL_MCP_STATUSES = new Set(["MCP_SERVER_STATUS_READY", "MCP_SERVER_STATUS_ERROR", "MCP_SERVER_STATUS_DISABLED_BY_ADMIN"]);

async function readEnabledMcpNames(file) {
  try {
    const parsed = JSON.parse((await readFile(file, "utf8")).replace(/^\uFEFF/, ""));
    return isRecord(parsed?.mcpServers) ? Object.entries(parsed.mcpServers).filter(([, s]) => s?.disabled !== true).map(([n]) => n) : [];
  } catch { return []; }
}

async function isPluginLoaded(pluginDir, enabled) {
  if (enabled === false) return false;
  for (const segments of PLUGIN_MANIFEST_PATHS) {
    try {
      const manifest = JSON.parse((await readFile(join(pluginDir, ...segments), "utf8")).replace(/^\uFEFF/, ""));
      return isRecord(manifest) && (manifest.disabled !== true || enabled === true);
    } catch (cause) {
      if (cause?.code === "ENOENT") continue;
      return false;
    }
  }
  return false;
}

export async function readAntigravityProfileMcpNames(profileDirectory) {
  if (typeof profileDirectory !== "string" || !profileDirectory) return [];
  const configDir = join(profileDirectory, "config");
  const names = await readEnabledMcpNames(join(configDir, "mcp_config.json"));
  let entries = [];
  try {
    entries = (await readdir(join(configDir, "plugins"), { withFileTypes: true })).filter((d) => d.isDirectory() || d.isSymbolicLink()).map((d) => d.name).sort();
  } catch { return names; }
  let prefs;
  try { prefs = JSON.parse((await readFile(join(configDir, "config.json"), "utf8")).replace(/^\uFEFF/, ""))?.plugins; } catch { prefs = undefined; }
  for (const plugin of entries) {
    const pluginDir = join(configDir, "plugins", plugin);
    if (!(await isPluginLoaded(pluginDir, prefs?.[plugin]?.enabled))) continue;
    names.push(...(await readEnabledMcpNames(join(pluginDir, "mcp_config.json"))).map((name) => `${plugin}_${name}`));
  }
  return names;
}

export function extractAntigravityLogHttpPort(logText) {
  if (typeof logText !== "string") return undefined;
  const match = /^I.* server\.go:\d+\] Language server listening on random port at (\d+) for HTTP\r?$/m.exec(logText);
  const port = match === null ? NaN : Number(match[1]);
  return Number.isInteger(port) && port >= 1 && port <= 65_535 ? port : undefined;
}

export async function waitForProfileMcpServers(profileDirectory, logFile, { fetchImpl = globalThis.fetch, pollIntervalMs = 250, timeoutMs = 10_000 } = {}) {
  const names = await readAntigravityProfileMcpNames(profileDirectory);
  if (names.length === 0 || typeof fetchImpl !== "function") return;
  let logText;
  try { logText = await readFile(logFile, "utf8"); } catch { return; }
  const port = extractAntigravityLogHttpPort(logText);
  if (port === undefined) return;
  const url = `http://127.0.0.1:${port}/exa.language_server_pb.LanguageServerService/GetMcpServerStates`;
  const deadline = Date.now() + timeoutMs;
  while (true) {
    try {
      const response = await fetchImpl(url, { method: "POST", headers: { "Connect-Protocol-Version": "1", "Content-Type": "application/json" }, body: "{}", redirect: "error" });
      if (!response.ok) return;
      const body = await response.json();
      const states = Array.isArray(body?.states) ? body.states : [];
      const complete = new Set(states.filter((s) => TERMINAL_MCP_STATUSES.has(s?.status) && typeof s?.spec?.serverName === "string").map((s) => s.spec.serverName));
      if (names.every((name) => complete.has(name))) return;
    } catch { return; }
    const remaining = deadline - Date.now();
    if (remaining <= 0) return;
    await new Promise((resolve) => setTimeout(resolve, Math.min(pollIntervalMs, remaining)).unref?.());
  }
}

export function createAntigravityPromptSteerBoundary() {
  let replyOpen = false, answeringSteer = false, replyEndsInText = false, answeredSteer = false;
  return {
    onSteerQueued: ({ previousPromptSettled, hasPendingSteers, hasAssistantReply }) => {
      if (!replyOpen && !hasPendingSteers && (hasAssistantReply || answeredSteer)) { answeringSteer = true; return "finalize_prior_reply"; }
      if (replyOpen || hasPendingSteers || !previousPromptSettled) return "defer";
      answeringSteer = true;
      return "none";
    },
    onSessionUpdate: ({ notification, ingestsOutput, hasPendingSteers, hasCompletedPreSteerReply, isKnownToolCall }) => {
      const update = notification?.update;
      if (update?.sessionUpdate === "usage_update") {
        replyOpen = false;
        const answered = replyEndsInText;
        replyEndsInText = false;
        if (hasPendingSteers) return "mark_reply_complete";
        if (!answeringSteer || !answered) return "none";
        answeringSteer = false; answeredSteer = true;
        return "finalize_reply";
      }
      if (!ingestsOutput || ((update?.sessionUpdate === "tool_call" || update?.sessionUpdate === "tool_call_update") && isKnownToolCall)) return "none";
      replyOpen = true; answeredSteer = false;
      if (update?.sessionUpdate === "agent_message_chunk") replyEndsInText = true;
      if (update?.sessionUpdate === "tool_call" || update?.sessionUpdate === "tool_call_update") replyEndsInText = false;
      if (!hasCompletedPreSteerReply || !hasPendingSteers) return "none";
      answeringSteer = true;
      return "release_deferred";
    },
    onPermissionRequest: ({ hasPendingSteers, hasCompletedPreSteerReply, isKnownToolCall }) => {
      if (isKnownToolCall) return "none";
      replyOpen = true; answeredSteer = false;
      if (!hasCompletedPreSteerReply || !hasPendingSteers) return "none";
      answeringSteer = true;
      return "release_deferred";
    },
    onUserInputRequest: ({ hasPendingSteers, hasCompletedPreSteerReply }) => {
      replyOpen = true; answeredSteer = false;
      if (!hasCompletedPreSteerReply || !hasPendingSteers) return "none";
      answeringSteer = true;
      return "release_deferred";
    },
  };
}

export function classifyAntigravityError(cause, message, detail, code) {
  const combined = `${message} ${detail} ${typeof cause?.data?.code === "string" ? cause.data.code : ""} ${typeof cause?.data?.reason === "string" ? cause.data.reason : ""} ${typeof cause?.data?.status === "string" ? cause.data.status : ""}`;
  if (code === -32603 && /No browser is available here/i.test(combined)) {
    return { kind: "auth", message: "Antigravity sign-in is required because no browser is available here. Sign in to Antigravity in Settings or via CLI before continuing." };
  }
  if (/SUBSCRIPTION_REQUIRED/i.test(combined)) {
    return { kind: "auth", message: "Antigravity requires an active subscription (SUBSCRIPTION_REQUIRED). Verify your Google/Antigravity subscription and sign in again." };
  }
  return undefined;
}
