// Orbyn's Pi extension: MCP tool bridge, client-boundary permission gate, compaction hooks,
// service-tier routing, and prompt-suggestion guard. Zero external dependencies, ESM-only.
//
// The MCP endpoint (a URL carrying the run's token) lives in an owner-only file named by
// ORBYN_PI_MCP_ENDPOINT_FILE, so the token never appears in argv, env, or protocol frames.
// This file is hashed by orbyn-core and verified by engine-host before every Pi launch.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import * as fsp from "node:fs/promises";
import * as os from "node:os";
import * as path from "node:path";
import * as url from "node:url";

const PROTOCOL_VERSION = "2025-06-18";
const TIMEOUT_MS = 300_000;
const DEFAULT_COMPACTION_RESERVE_TOKENS = 16_384;

export const RUNTIME_MODE_ENV = "ORBYN_PI_RUNTIME_MODE";
export const T3_RUNTIME_MODE_ENV = "T3_PI_RUNTIME_MODE";
export const EXTENSION_PATH_ENV = "ORBYN_PI_EXTENSION_PATH";
export const SUGGESTION_GUARD_ENV = "ORBYN_PI_SUGGESTION_GUARD";
export const T3_SUGGESTION_GUARD_ENV = "T3_PI_SUGGESTION_GUARD";
export const CACHE_SESSION_ID_ENV = "ORBYN_PI_CACHE_SESSION_ID";
export const T3_CACHE_SESSION_ID_ENV = "T3_PI_CACHE_SESSION_ID";

export const RUNTIME_MODE_COMMAND = "orbyn-runtime-mode";
export const SERVICE_TIER_COMMAND = "orbyn-service-tier";
export const PREPARED_COMPACTION_COMMAND = "orbyn-prepared-compaction";
export const COMPACTION_POINT_COMMAND = "orbyn-compaction-point";
export const COMPACTION_POINT_STATUS = "orbyn-compaction-point";

const READ_ONLY_TOOLS = new Set(["read", "grep", "find", "ls"]);
const FILE_CHANGE_TOOLS = new Set(["edit", "write"]);
const BUILTIN_TOOL_SEARCH_PATHS = new Set(["builtin:tool-search", "<builtin:tool-search>"]);
const ANTHROPIC_FAST_MODE_MODELS = new Set(["claude-fable-5-2", "claude-mythos-5-2", "claude-opus-5-5"]);

function env(name) {
  const value = process.env[name];
  return value && value.length > 0 ? value : undefined;
}

export function normalizeRuntimeMode(value) {
  if (value === undefined || value === null || value === "") return undefined;
  const raw = String(value).trim().toLowerCase();
  if (raw === "supervised" || raw === "approval-required" || raw === "auto") return "supervised";
  if (raw === "auto-edits" || raw === "auto-accept-edits") return "auto-edits";
  if (raw === "full-access" || raw === "full") return "full-access";
  return undefined;
}

function readEnvRuntimeMode() {
  return normalizeRuntimeMode(env(RUNTIME_MODE_ENV) ?? env(T3_RUNTIME_MODE_ENV)) ?? "supervised";
}

function isInside(root, target) {
  const normRoot = process.platform === "win32" ? root.toLowerCase() : root;
  const normTarget = process.platform === "win32" ? target.toLowerCase() : target;
  return normTarget.startsWith(normRoot.endsWith(path.sep) ? normRoot : normRoot + path.sep) && normTarget !== normRoot;
}

// Pi's built-in edit/write normalize these forms before resolving against cwd.
// Windows shell aliases, device paths, and ambiguous names are left for confirmation.
export function resolveEditPath(input, cwd) {
  let target = input.replace(/[\u00A0\u2000-\u200A\u202F\u205F\u3000]/g, " ");
  if (target.startsWith("@")) target = target.slice(1);
  if (target === "~") target = os.homedir();
  else if (target.startsWith("~/") || (process.platform === "win32" && target.startsWith("~\\"))) {
    target = path.join(os.homedir(), target.slice(2));
  }
  if (target.startsWith("file://")) target = url.fileURLToPath(target);
  if (target.length === 0 || target.includes("\0")) return undefined;
  if (process.platform === "win32") {
    if (target.startsWith("/") || target.startsWith("\\") || /^[a-z]:(?![\\/])/i.test(target)) return undefined;
    const segments = target.replace(/^[a-z]:/i, "").split(/[\\/]/);
    if (
      segments.some(
        (segment) =>
          segment !== "." &&
          segment !== ".." &&
          (/[. ]$/.test(segment) ||
            /[:<>"|?*]/.test(segment) ||
            /^(con|conin\$|conout\$|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³]) *(?:\.|$)/i.test(segment)),
      )
    ) {
      return undefined;
    }
  }
  return path.resolve(cwd, target);
}

export async function isWorkspaceEdit(toolName, input, cwd) {
  if (typeof input !== "object" || input === null || typeof input.path !== "string" || typeof cwd !== "string" || !path.isAbsolute(cwd)) {
    return false;
  }
  try {
    const root = await fsp.realpath(cwd);
    const target = resolveEditPath(input.path, cwd);
    if (target === undefined || (!isInside(cwd, target) && !isInside(root, target))) return false;
    let candidate = target;
    for (;;) {
      const real = await fsp.realpath(candidate).catch((error) => {
        if (toolName === "write" && error?.code === "ENOENT") return undefined;
        throw error;
      });
      if (real !== undefined) {
        if (candidate === target) {
          if (!isInside(root, real)) return false;
          const file = await fsp.stat(real);
          return file.isFile() && file.nlink === 1;
        }
        return (real === root || isInside(root, real)) && (await fsp.stat(real)).isDirectory();
      }
      const exists = await fsp.lstat(candidate).then(
        () => true,
        (error) => {
          if (error?.code === "ENOENT") return false;
          throw error;
        },
      );
      const parent = path.dirname(candidate);
      if (exists || parent === candidate) return false;
      candidate = parent;
    }
  } catch {
    return false;
  }
}

export function toolInputSummary(input) {
  let text;
  try {
    text = JSON.stringify(input, null, 2) ?? String(input);
  } catch {
    text = String(input);
  }
  if (text.length <= 4_000) return text;
  const hash = createHash("sha256").update(text, "utf16le").digest("hex");
  return `${text.slice(0, 4_000)}\n... ${text.length - 4_000} more characters not shown (sha256 ${hash})`;
}

export function preserveToolOutput(preparation) {
  if (!preparation || typeof preparation !== "object") return;
  const withTail = (message) => {
    if (
      message?.role !== "toolResult" ||
      !Array.isArray(message.content) ||
      !message.content.every((part) => part?.type === "text" && typeof part.text === "string")
    ) {
      return [message];
    }
    const output = message.content.map((part) => part.text).join("");
    if (output.length <= 2_000) return [message];
    const tail = output.slice(Math.max(2_000, output.length - 750)).toWellFormed();
    return [message, { ...message, content: [{ type: "text", text: `[end of preceding tool result]\n${tail}` }] }];
  };
  if (Array.isArray(preparation.messagesToSummarize)) {
    preparation.messagesToSummarize = preparation.messagesToSummarize.flatMap(withTail);
  }
  if (Array.isArray(preparation.turnPrefixMessages)) {
    preparation.turnPrefixMessages = preparation.turnPrefixMessages.flatMap(withTail);
  }
}

export default async function (pi) {
  const suggestionGuard = env(SUGGESTION_GUARD_ENV) === "1" || env(T3_SUGGESTION_GUARD_ENV) === "1";
  const cacheSessionId = env(CACHE_SESSION_ID_ENV) ?? env(T3_CACHE_SESSION_ID_ENV);
  let activeRuntimeMode = readEnvRuntimeMode();
  let serviceTier;
  let reportsCompactionPoint = false;
  let preparedCompaction;

  const registerCommand = (name, def) => {
    if (typeof pi.registerCommand === "function") pi.registerCommand(name, def);
  };
  const on = (event, handler) => {
    if (typeof pi.on === "function") pi.on(event, handler);
  };

  registerCommand(RUNTIME_MODE_COMMAND, {
    description: "Update the Orbyn permission runtime mode for this Pi session",
    handler: async (args) => {
      const next = normalizeRuntimeMode(args);
      if (next !== undefined) activeRuntimeMode = next;
    },
  });

  registerCommand(SERVICE_TIER_COMMAND, {
    description: "Set the service tier Orbyn sends with provider requests",
    handler: async (args) => {
      const trimmed = typeof args === "string" ? args.trim() : "";
      serviceTier = trimmed.length > 0 && trimmed !== "standard" ? trimmed : undefined;
    },
  });

  const reportCompactionPoint = (model, ctx, cleared = false) => {
    if (!reportsCompactionPoint || typeof ctx?.ui?.setStatus !== "function") return;
    const settings = typeof pi.getSettings === "function" ? pi.getSettings() : undefined;
    const compaction = settings?.compaction ?? {};
    const key = model === undefined ? undefined : `${model.provider}/${model.id}`;
    const reserve =
      settings === undefined || key === undefined || compaction.enabled === false
        ? undefined
        : (compaction.modelOverrides?.[key]?.reserveTokens ?? compaction.reserveTokens ?? DEFAULT_COMPACTION_RESERVE_TOKENS);
    const tokens = reserve === undefined ? 0 : (model.contextWindow ?? 0) - reserve;
    ctx.ui.setStatus(
      COMPACTION_POINT_STATUS,
      tokens > 0 || cleared ? JSON.stringify({ model: key, tokens, cleared: cleared || undefined }) : undefined,
    );
  };

  const invalidateCompaction = (model, ctx) => {
    const cleared = preparedCompaction !== undefined;
    preparedCompaction = undefined;
    reportCompactionPoint(model, ctx, cleared);
  };

  on("agent_start", (_event, ctx) => reportCompactionPoint(ctx?.model, ctx));
  on("model_select", (event, ctx) => invalidateCompaction(event?.model, ctx));
  on("session_shutdown", (event, ctx) => {
    if (event?.reason === "reload") invalidateCompaction(undefined, ctx);
  });

  registerCommand(COMPACTION_POINT_COMMAND, {
    description: "Report where Pi compacts for Orbyn background compaction",
    handler: async (args, ctx) => {
      reportsCompactionPoint = (typeof args === "string" ? args.trim() : "") !== "off";
      if (reportsCompactionPoint) reportCompactionPoint(ctx?.model, ctx);
      else ctx?.ui?.setStatus?.(COMPACTION_POINT_STATUS, undefined);
    },
  });

  registerCommand(PREPARED_COMPACTION_COMMAND, {
    description: "Install a prepared compaction summary computed on a session copy",
    handler: async (args) => {
      const encoded = typeof args === "string" ? args.trim() : "";
      if (!encoded) {
        preparedCompaction = undefined;
        return;
      }
      try {
        preparedCompaction = JSON.parse(Buffer.from(encoded, "base64").toString("utf8"));
      } catch {
        preparedCompaction = undefined;
      }
    },
  });

  on("session_compact", () => {
    preparedCompaction = undefined;
  });

  on("session_before_compact", (event, ctx) => {
    const preparation = event?.preparation;
    if (event?.customInstructions) {
      preserveToolOutput(preparation);
      return;
    }
    const prepared = preparedCompaction;
    if (prepared !== undefined && preparation) {
      const modelKey = ctx?.model ? `${ctx.model.provider}/${ctx.model.id}` : undefined;
      const sessionFile = ctx?.sessionManager?.getSessionFile?.();
      const entries = Array.isArray(event.branchEntries) ? event.branchEntries : [];
      const leaf = entries.findIndex((entry) => entry?.id === prepared.leafId);
      const kept = entries.findIndex((entry) => entry?.id === prepared.firstKeptEntryId);
      const editedAfterLeaf = leaf !== -1 && entries.slice(leaf + 1).some((entry) => entry?.type === "compaction" || entry?.type === "context_edit");
      const reserve = preparation.settings?.reserveTokens;
      const contextWindow = ctx?.model?.contextWindow;
      const point = (contextWindow ?? Number.NaN) - reserve;
      const room = event.reason === "threshold" ? Math.min(preparation.settings?.keepRecentTokens ?? 0, point / 10) : 0;
      const after = prepared.estimatedTokensAfter + Math.max(0, preparation.tokensBefore - prepared.tokensBefore);
      if (
        modelKey === prepared.model &&
        sessionFile === prepared.sessionFile &&
        leaf !== -1 &&
        kept !== -1 &&
        kept <= leaf &&
        !editedAfterLeaf &&
        Number.isFinite(reserve) &&
        reserve >= 0 &&
        after < point - room
      ) {
        return {
          compaction: {
            summary: prepared.summary,
            firstKeptEntryId: prepared.firstKeptEntryId,
            tokensBefore: preparation.tokensBefore,
            usage: prepared.usage,
            details: prepared.details,
          },
        };
      }
    }
    preserveToolOutput(preparation);
  });

  on("before_provider_request", (event, ctx) => {
    const payload = event?.payload;
    if (typeof payload !== "object" || payload === null || Array.isArray(payload)) return;
    const replacement = { ...payload };
    let changed = false;
    if (cacheSessionId && typeof ctx?.sessionManager?.getSessionId === "function" && replacement.prompt_cache_key === ctx.sessionManager.getSessionId()) {
      replacement.prompt_cache_key = cacheSessionId;
      changed = true;
    }
    if (ctx?.model?.provider === "openrouter") {
      for (const key of ["max_tokens", "max_completion_tokens"]) {
        const limit = replacement[key];
        if (typeof limit === "number" && Number.isFinite(limit) && limit > 32_768) {
          replacement[key] = 32_768;
          changed = true;
        }
      }
    }
    const tiers = ctx?.model?.serviceTiers;
    const advertised = serviceTier !== undefined && Array.isArray(tiers) && tiers.some((tier) => tier?.id === serviceTier);
    if (serviceTier === "fast" && ctx?.model?.api === "anthropic-messages") {
      if (advertised || (tiers == null && ANTHROPIC_FAST_MODE_MODELS.has(ctx.model.id))) {
        replacement.speed = "fast";
        changed = true;
      }
    } else if (advertised) {
      replacement.service_tier = serviceTier;
      changed = true;
    }
    if (changed) return replacement;
  });

  if (cacheSessionId) {
    on("before_provider_headers", (event, ctx) => {
      if (!event?.headers || typeof ctx?.sessionManager?.getSessionId !== "function") return;
      const own = ctx.sessionManager.getSessionId();
      for (const [name, value] of Object.entries(event.headers)) {
        if (value === own) event.headers[name] = cacheSessionId;
      }
    });
  }

  const readOnlyMcpTools = new Set();
  const hasBuiltinToolSearch = () =>
    typeof pi.getAllTools === "function" &&
    pi.getAllTools().some((tool) => tool?.name === "tool_search" && BUILTIN_TOOL_SEARCH_PATHS.has(tool.sourceInfo?.path ?? ""));
  const isBuiltinTool = (name) =>
    (typeof pi.getAllTools === "function" ? pi.getAllTools() : []).some(
      (tool) =>
        tool?.name === name &&
        tool.sourceInfo?.source === "builtin" &&
        (tool.sourceInfo.path === `builtin:${name}` || tool.sourceInfo.path === `<builtin:${name}>`),
    );
  const isReadOnlyMcpTool = (name) => {
    if (!readOnlyMcpTools.has(name)) return false;
    const extensionPath = env(EXTENSION_PATH_ENV);
    if (extensionPath === undefined || typeof pi.getAllTools !== "function") return true;
    return pi
      .getAllTools()
      .some((tool) => tool?.name === name && typeof tool.sourceInfo?.path === "string" && path.resolve(tool.sourceInfo.path) === path.resolve(extensionPath));
  };

  on("tool_call", async (event, ctx) => {
    if (suggestionGuard) {
      return { block: true, reason: "Tools are unavailable while predicting the next prompt." };
    }
    if (activeRuntimeMode === "full-access") return;
    const toolName = event?.toolName;
    const input = event?.input;
    if (toolName === "tool_search" && hasBuiltinToolSearch()) return;
    if (READ_ONLY_TOOLS.has(toolName) && isBuiltinTool(toolName)) return;
    if (isReadOnlyMcpTool(toolName)) return;
    if (activeRuntimeMode === "auto-edits" && FILE_CHANGE_TOOLS.has(toolName) && isBuiltinTool(toolName) && (await isWorkspaceEdit(toolName, input, ctx?.cwd))) {
      return;
    }
    if (typeof ctx?.ui?.confirm !== "function") {
      return { block: true, reason: "Approval UI unavailable" };
    }
    const approved = await ctx.ui.confirm(`Allow ${toolName}?`, toolInputSummary(input), { signal: ctx.signal });
    if (!approved) {
      return { block: true, reason: `${toolName} was declined in Orbyn.` };
    }
  });

  // ---- Orbyn MCP bridge ---------------------------------------------------------------------------------------------
  const file = env("ORBYN_PI_MCP_ENDPOINT_FILE");
  if (!file) return;
  let endpoint;
  try {
    endpoint = readFileSync(file, "utf8").trim();
  } catch {
    return;
  }
  if (!endpoint) return;

  let next = 0;
  const rpc = async (method, params, signal) => {
    const response = await fetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: ++next, method, params }),
      signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(TIMEOUT_MS)]) : AbortSignal.timeout(TIMEOUT_MS),
    });
    if (!response.ok) throw new Error(`Orbyn answered ${response.status}.`);
    const reply = await response.json();
    if (reply.error) throw new Error(String(reply.error.message ?? "Orbyn refused the call."));
    return reply.result;
  };

  let tools;
  try {
    await rpc("initialize", { protocolVersion: PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: "orbyn-pi-extension", version: "1" } });
    tools = (await rpc("tools/list", {})).tools;
  } catch {
    return;
  }
  if (!Array.isArray(tools)) return;

  for (const tool of tools) {
    if (typeof tool?.name !== "string") continue;
    if (tool.annotations?.readOnlyHint === true) readOnlyMcpTools.add(tool.name);
    pi.registerTool({
      name: tool.name,
      label: tool.name,
      description: typeof tool.description === "string" ? tool.description : tool.name,
      parameters: tool.inputSchema ?? { type: "object", properties: {} },
      async execute(_id, params, signal) {
        const result = await rpc("tools/call", { name: tool.name, arguments: params ?? {} }, signal);
        const content = Array.isArray(result?.content) ? result.content : [{ type: "text", text: JSON.stringify(result ?? null) }];
        if (result?.isError) throw new Error(content.map((part) => part?.text ?? "").join("\n") || "The tool failed.");
        return { content, details: {} };
      },
    });
  }
}
