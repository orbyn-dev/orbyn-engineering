import { constants } from "node:fs";
import { access } from "node:fs/promises";
import { delimiter, join } from "node:path";
import { envValue } from "../shared.mjs";

export const SDK_VERSION = "1.4.6"; // keep equal to package.json (a test checks it)

export const START_TIMEOUT_MS = 20_000;
export const REQUEST_TIMEOUT_MS = 30_000;
export const WAKE_GRACE_MS = 5_000;
export const CANCEL_GRACE_MS = 5_000;
export const ASK_MODE = "promptUnmatched";
export const ASK_PROFILE = ":ask-me";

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
