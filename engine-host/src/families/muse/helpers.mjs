import { constants } from "node:fs";
import { access, readFile } from "node:fs/promises";
import { basename, delimiter, extname, join } from "node:path";
import { envValue } from "../shared.mjs";

export const SDK_VERSION = "1.4.6"; // keep equal to package.json (a test checks it)

export const START_TIMEOUT_MS = 20_000;
export const REQUEST_TIMEOUT_MS = 30_000;
export const ONE_SHOT_TIMEOUT_MS = 180_000;
export const WAKE_GRACE_MS = 5_000;
export const CANCEL_GRACE_MS = 5_000;
export const ASK_MODE = "promptUnmatched";
export const ASK_PROFILE = ":ask-me";
export const AUTO_PROFILE = ":auto-review";
export const FULL_ACCESS_MODE = "allowAll";
export const FULL_ACCESS_PROFILE = ":unrestricted";

export const AUTH = /not logged in|log ?in|unauthori[sz]ed|authentication|sign in|api key/i;
export const LIMIT = /rate.?limit|usage limit|quota/i;

export const owned = new WeakSet();
export const hostError = (name, message, kind, cause) => {
  const error = Object.assign(new Error(message, cause ? { cause } : undefined), { name, kind });
  owned.add(error);
  return error;
};

export const notFound = (binary, explicit) =>
  hostError("MuseNotFound", explicit ? `Muse Code was not found at ${binary}.` : "Muse Code is not installed or not on PATH.", "engine");

/** Muse validates turn roots on Windows in verbatim form (T3: museVerbatimPath). */
export function verbatimPath(path) {
  if (path.startsWith("\\\\?\\")) return path;
  return path.startsWith("\\\\") ? `\\\\?\\UNC\\${path.slice(2)}` : `\\\\?\\${path}`;
}

/**
 * True when `binary` names no runnable file: a path that does not exist, or a bare name found on no PATH entry.
 * The SDK writes `initialize` before the spawn error arrives, so a missing program can surface as `write EPIPE`
 * instead of ENOENT; this tells the two apart. Not applied on Windows, where the launcher resolves the name.
 */
export async function programMissing(binary, env = process.env, platform = process.platform) {
  if (platform === "win32") return false;
  const dirs = /[\\/]/.test(binary) ? [""] : (envValue(env, "PATH") ?? "").split(delimiter).filter(Boolean);
  for (const dir of dirs) {
    try {
      await access(dir === "" ? binary : join(dir, binary), constants.X_OK);
      return false;
    } catch (error) {
      if (error?.code !== "ENOENT" && error?.code !== "ENOTDIR") return false; // exists but not runnable: not "missing"
    }
  }
  return true;
}

/** Maps a thrown SDK error to the protocol's closed `kind` set, without the SDK's own `kind` leaking into a cause. */
export function museError(cause, fallback = "engine") {
  if (owned.has(cause)) return cause;
  const name = cause?.name;
  const text = String(cause?.message ?? cause);
  if (name === "MuseHostStartError") {
    if (cause.failure?.kind === "spawnFailed" && cause.failure.error?.code === "ENOENT") {
      return notFound("muse", false);
    }
    const tail = cause.stderrTail?.findLast?.((line) => line.trim())?.trim();
    const kind = AUTH.test(`${text} ${tail ?? ""}`) ? "auth" : "engine";
    return hostError("MuseStartFailed", kind === "auth" ? "Sign in to Muse Code with `muse login`." : `Muse Code did not start${tail ? `: ${tail}` : "."}`, kind);
  }
  let kind = fallback;
  if (name === "MspError") {
    const k = cause.kind;
    if (k === "sessionNotFound" || k === "notFound" || k === "sessionNotLoaded") kind = "session_lost";
    else if (k === "invalidParams" || k === "invalidRequest" || k === "inputTooLarge") kind = "invalid_request";
    else if (k === "capabilityRequired" || k === "methodNotFound") kind = "unsupported";
    else if (k === "overloaded" || k === "backpressured") kind = "network";
    else if (k === "cancelled" || k === "interrupted") kind = "cancelled";
    else if (AUTH.test(text)) kind = "auth";
    else if (LIMIT.test(text)) kind = "rate_limit";
  } else if (AUTH.test(text)) kind = "auth";
  else if (LIMIT.test(text)) kind = "rate_limit";
  const error = Object.assign(new Error(text), { name: name ?? "Error", kind, ...(typeof cause?.code === "string" ? { code: cause.code } : {}) });
  owned.add(error);
  return error;
}

export const retryFor = (kind, resetsAt) =>
  kind === "rate_limit" ? { why: "rate_limit", ...(resetsAt ? { resetsAt } : {}) } : kind === "network" ? { why: "network" } : undefined;

export const usageOf = (u) =>
  u && typeof u === "object"
    ? { inputTokens: u.inputTokens, outputTokens: u.outputTokens, cachedInputTokens: u.cacheReadTokens ?? u.cachedTokens, reasoningTokens: u.reasoningTokens }
    : undefined;

const LATEST_DATE_MS = 8.64e15;
const finite = (n) => typeof n === "number" && Number.isFinite(n);
const dateMs = (n) => finite(n) && n > 0 && n <= LATEST_DATE_MS;
const clampPercent = (n) => Math.min(100, Math.max(0, n));

/** The account-wide `usage/changed` report (T3 MuseSubscriptionUsage); anything malformed is dropped. */
export function museSubscription(params) {
  const { observedAtMs, tier, window: w, weekly } = params ?? {};
  if (!dateMs(observedAtMs) || typeof tier !== "string") return undefined;
  if (!(finite(w?.usedPercent) && w.usedPercent >= 0 && finite(w.windowDurationMins) && w.windowDurationMins > 0 && dateMs(w.resetsAtMs))) return undefined;
  if (!(finite(weekly?.usedPercent) && weekly.usedPercent >= 0 && dateMs(weekly.resetsAtMs))) return undefined;
  return { observedAtMs, tier, window: { usedPercent: w.usedPercent, windowDurationMins: w.windowDurationMins, resetsAtMs: w.resetsAtMs }, weekly: { usedPercent: weekly.usedPercent, resetsAtMs: weekly.resetsAtMs } };
}

/** The report as limit windows, its tier as the plan label (T3 usageLimits.ts). */
export function museLimits(usage) {
  const iso = (ms) => new Date(ms).toISOString();
  const tier = usage.tier.trim();
  return {
    checkedAt: iso(usage.observedAtMs),
    windows: [
      { id: "session", kind: "session", label: "Session", usedPercent: clampPercent(usage.window.usedPercent), resetsAt: iso(usage.window.resetsAtMs), windowDurationMins: usage.window.windowDurationMins },
      { id: "weekly", kind: "weekly", label: "Weekly", usedPercent: clampPercent(usage.weekly.usedPercent), resetsAt: iso(usage.weekly.resetsAtMs), windowDurationMins: 7 * 24 * 60 },
    ],
    ...(tier ? { authLabel: tier } : {}),
  };
}

const EFFORT_LABELS = { none: "None", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra High", max: "Max", ultra: "Ultra" };
const FALLBACK_EFFORTS = ["low", "medium", "high", "xhigh", "max"];

/** T3 modelCatalog.ts: efforts the model reports (known ones only); without a report, the fallback list defaulting to high. */
export function museModels(catalog) {
  if (catalog?.providerId !== "meta" || !Array.isArray(catalog.models)) throw hostError("MuseCatalog", "Muse returned a catalog for another provider.", "engine");
  const seen = new Set();
  const out = [];
  for (const model of catalog.models) {
    if (!model || typeof model.modelId !== "string" || model.modelId === "" || model.providerId !== "meta" || seen.has(model.modelId)) continue;
    seen.add(model.modelId);
    const reported = Array.isArray(model.variants);
    const efforts = (reported ? model.variants : FALLBACK_EFFORTS).filter((e) => Object.hasOwn(EFFORT_LABELS, e));
    const preferred = reported ? model.defaultReasoningEffort : "high";
    const defaultEffort = efforts.find((e) => e === preferred) ?? efforts[0];
    const label = typeof model.displayLabel === "string" ? model.displayLabel.trim() : "";
    const name = !label ? model.modelId : label === model.modelId && label.startsWith("muse-") ? label.replaceAll("-", " ").replace(/\b[a-z]/g, (c) => c.toUpperCase()) : label;
    out.push({
      id: model.modelId,
      name,
      isDefault: model.isDefault === true,
      efforts: efforts.map((id) => {
        const description = model.reasoningEffortVariants?.find?.((v) => v?.tier === id)?.description;
        return { id, label: EFFORT_LABELS[id], ...(id === defaultEffort ? { isDefault: true } : {}), ...(typeof description === "string" && description ? { description } : {}) };
      }),
      ...(defaultEffort ? { defaultEffort } : {}),
    });
  }
  return { models: out };
}

export const requirementKey = (approval) => JSON.stringify(approval?.currentRequirementId ?? null);

/** Normalizes Orbyn session mode spellings to Muse's three policy tiers. */
export function normalizeMuseMode(mode) {
  if (mode === "full-access" || mode === "full_access") return "full-access";
  if (mode === "auto") return "auto";
  return "supervised";
}

export function museApprovalMode(mode) {
  return normalizeMuseMode(mode) === "full-access" ? FULL_ACCESS_MODE : ASK_MODE;
}

export function musePermissionProfile(mode) {
  const normalized = normalizeMuseMode(mode);
  if (normalized === "full-access") return FULL_ACCESS_PROFILE;
  return normalized === "auto" ? AUTO_PROFILE : ASK_PROFILE;
}

export function museServeArgs({ readOnly = false, sessionLogging = false, mode, disableSandbox = false } = {}) {
  const args = ["serve"];
  if (readOnly) {
    args.push("--disable-shell", "--disable-write");
    if (sessionLogging !== true) args.push("--no-session-log");
  } else {
    args.push("--trust-workspace");
    if (normalizeMuseMode(mode) === "full-access" || disableSandbox === true) args.push("--disable-sandbox");
  }
  return args;
}

export function museInitializeParams(readOnly = false) {
  return {
    clientInfo: { name: "orbyn", title: "Orbyn", version: "1" },
    capabilities: { requestedCapabilities: readOnly ? [] : ["sessionMcp"] },
  };
}

/**
 * Builds Muse's `config: { mcpServers }` block from `options.mcpServers` and/or `options.mcpUrl`.
 * Returns `undefined` when no valid HTTP MCP server entries are supplied.
 */
export function buildMuseMcpConfig(options = {}) {
  const servers = {};
  if (options.mcpServers !== undefined) {
    if (typeof options.mcpServers !== "object" || options.mcpServers === null || Array.isArray(options.mcpServers)) {
      throw hostError("InvalidMcpServers", "options.mcpServers must be an object.", "invalid_request");
    }
    for (const [name, raw] of Object.entries(options.mcpServers)) {
      if (!name) continue;
      if (typeof raw === "string" && raw.length > 0) {
        servers[name] = { transport: "streamableHttp", mode: "optional", url: raw };
        continue;
      }
      if (!raw || typeof raw !== "object" || typeof raw.url !== "string" || raw.url.length === 0) continue;
      const headers = raw.headers && typeof raw.headers === "object" && !Array.isArray(raw.headers) ? raw.headers : undefined;
      servers[name] = {
        transport: typeof raw.transport === "string" && raw.transport ? raw.transport : "streamableHttp",
        mode: typeof raw.mode === "string" && raw.mode ? raw.mode : "optional",
        url: raw.url,
        ...(headers ? { headers } : {}),
      };
    }
  }
  if (typeof options.mcpUrl === "string" && options.mcpUrl.length > 0) {
    const name = typeof options.mcpServerName === "string" && options.mcpServerName ? options.mcpServerName : "orbyn";
    if (!Object.hasOwn(servers, name)) {
      const headers =
        options.mcpHeaders && typeof options.mcpHeaders === "object" && !Array.isArray(options.mcpHeaders)
          ? options.mcpHeaders
          : typeof options.mcpAuthorization === "string" && options.mcpAuthorization
            ? { Authorization: options.mcpAuthorization }
            : undefined;
      servers[name] = {
        transport: "streamableHttp",
        mode: "optional",
        url: options.mcpUrl,
        ...(headers ? { headers } : {}),
      };
    }
  }
  return Object.keys(servers).length > 0 ? { mcpServers: servers } : undefined;
}

const IMAGE_EXTENSIONS = new Map([
  [".png", "image/png"],
  [".jpg", "image/jpeg"],
  [".jpeg", "image/jpeg"],
  [".gif", "image/gif"],
  [".webp", "image/webp"],
]);

/** Detects common image MIME types from magic bytes (PNG, JPEG, GIF, WebP). */
export function detectImageMimeType(bytes) {
  if (!bytes || bytes.length < 4) return undefined;
  if (
    bytes.length >= 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47 &&
    bytes[4] === 0x0d &&
    bytes[5] === 0x0a &&
    bytes[6] === 0x1a &&
    bytes[7] === 0x0a
  ) {
    return "image/png";
  }
  if (bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) return "image/jpeg";
  if (
    bytes.length >= 6 &&
    bytes[0] === 0x47 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x38 &&
    (bytes[4] === 0x37 || bytes[4] === 0x39) &&
    bytes[5] === 0x61
  ) {
    return "image/gif";
  }
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    return "image/webp";
  }
  return undefined;
}

/**
 * Builds the `turn/start` `input` array for Muse from prompt text and optional attachments.
 * Non-image/file attachments append their paths cleanly to the prompt text.
 * Image attachments read file bytes (or accept pre-supplied `base64Data`), detect MIME type,
 * and append `{ type: "image", base64Data, mediaType }` parts alongside `{ type: "text", text }`.
 */
export async function buildMuseTurnInput(text, attachments) {
  if (attachments === undefined || attachments.length === 0) return [{ type: "text", text }];
  if (!Array.isArray(attachments)) throw hostError("InvalidMessage", "message.attachments must be a list.", "invalid_request");

  let promptText = text;
  const imageParts = [];

  for (const raw of attachments) {
    const isString = typeof raw === "string";
    if (!isString && (!raw || typeof raw !== "object")) {
      throw hostError("InvalidAttachment", "Attachment must be a path string or object.", "invalid_request");
    }
    const path = isString ? raw : typeof raw.path === "string" && raw.path.length > 0 ? raw.path : undefined;
    const preBase64 = !isString && typeof raw.base64Data === "string" && raw.base64Data.length > 0 ? raw.base64Data : undefined;
    const explicitMime = !isString
      ? (typeof raw.mediaType === "string" && raw.mediaType) || (typeof raw.mimeType === "string" && raw.mimeType) || undefined
      : undefined;
    const extMime = path ? IMAGE_EXTENSIONS.get(extname(path).toLowerCase()) : undefined;
    const isImage =
      preBase64 !== undefined ||
      (!isString && raw.type === "image") ||
      (explicitMime !== undefined && explicitMime.toLowerCase().startsWith("image/")) ||
      extMime !== undefined;

    if (isImage) {
      let bytes;
      let base64Data;
      if (preBase64 !== undefined) {
        base64Data = preBase64;
        bytes = Buffer.from(preBase64, "base64");
      } else {
        if (!path) throw hostError("InvalidAttachment", "Image attachment requires a path or base64Data.", "invalid_request");
        try {
          bytes = await readFile(path);
        } catch (cause) {
          throw hostError("InvalidAttachment", `Could not read image attachment at ${path}.`, "invalid_request", cause);
        }
        base64Data = bytes.toString("base64");
      }
      const mediaType = detectImageMimeType(bytes) ?? explicitMime ?? extMime;
      if (!mediaType) {
        throw hostError("InvalidAttachment", "Could not determine image media type.", "invalid_request");
      }
      imageParts.push({ type: "image", base64Data, mediaType });
      continue;
    }

    if (!path) throw hostError("InvalidAttachment", "File attachment requires a non-empty path.", "invalid_request");
    const name = !isString && typeof raw.name === "string" && raw.name.length > 0 ? raw.name : basename(path);
    const note = `[Attached file "${name}" is saved at: ${path}]`;
    promptText = promptText ? `${promptText}\n\n${note}` : note;
  }

  const input = [];
  if (promptText.length > 0 || imageParts.length === 0) input.push({ type: "text", text: promptText });
  input.push(...imageParts);
  return input;
}
