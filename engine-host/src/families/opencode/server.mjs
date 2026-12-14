import { spawn } from "node:child_process";
import { withTimeout } from "../shared.mjs";

export const SDK_VERSION = "2.3.2"; // keep equal to package.json (a test checks it)

export const ASK_EVERYTHING = [{ action: "*", resource: "*", effect: "ask" }];
export const START_TIMEOUT_MS = 20_000;
export const CONNECT_TIMEOUT_MS = 10_000;
export const INFO_TIMEOUT_MS = 5_000;
export const EXECUTION_END = new Set(["session.execution.succeeded", "session.execution.failed", "session.execution.interrupted"]);
export const WAKE_GRACE_MS = 3000; // after the last subagent ends, wait this long for the parent's own wake turn
export const MAX_HOLD_MS = 30 * 60_000; // a held run is released after this long whatever the subagents do
export const MODELS_TIMEOUT_MS = 10_000;
export const HISTORY_PAGE = 100;
export const HISTORY_MAX_PAGES = 500;
export const HISTORY_BUDGET_BYTES = 6 * 1024 * 1024; // under the 8 MiB frame cap, leaving room for the envelope

export const hostError = (name, message, kind, cause) => Object.assign(new Error(message, cause ? { cause } : undefined), { name, kind });

export const compactModelParams = (model) => {
  if (typeof model === "string") {
    const slash = model.indexOf("/");
    if (slash > 0 && slash < model.length - 1) return { providerID: model.slice(0, slash), modelID: model.slice(slash + 1) };
    return undefined;
  }
  if (model && typeof model === "object") {
    const providerID = typeof model.providerID === "string" && model.providerID ? model.providerID : undefined;
    const modelID = typeof model.modelID === "string" && model.modelID ? model.modelID : typeof model.id === "string" && model.id ? model.id : undefined;
    if (providerID && modelID) return { providerID, modelID };
  }
  return undefined;
};

export function kindOfStatus(status, text = "") {
  if (status === 401 || status === 403 || /unauthori[sz]ed|authentication|api key|not logged in/i.test(text)) return "auth";
  if (status === 429 || /rate.?limit|usage limit|quota/i.test(text)) return "rate_limit";
  if (status === 503 || status === 529) return "network";
  return "engine";
}

/** Maps a thrown client error to the protocol's closed `kind` set. */
export function clientError(cause, fallback = "engine") {
  if (cause?.kind) return cause;
  const name = cause?.name;
  let kind = fallback;
  if (name === "SessionNotFoundError" || cause?.status === 404) kind = "session_lost";
  else if (name === "UnauthorizedError") kind = "auth";
  else if (name === "ClientError" && cause.reason === "Transport") kind = "network";
  else if (name === "ClientError" || typeof cause?.status === "number") kind = kindOfStatus(cause.status, String(cause?.message));
  return Object.assign(new Error(String(cause?.message ?? cause), { cause }), { name: name ?? "Error", kind, ...(typeof cause?.status === "number" ? { status: cause.status } : {}) });
}

export const retryFor = (kind, status) =>
  kind === "rate_limit" ? { why: "rate_limit" } : kind === "network" ? { why: status === 529 ? "overloaded" : "network" } : undefined;

const ANSI_COLOR = /\u001b\[[0-9;]*m/g; // a colored banner (FORCE_COLOR in the environment) must not leak codes into the URL

/** Starts `opencode serve` and resolves with its URL once it prints where it listens. */
export async function spawnServer({ command, args, env, cwd }) {
  const child = spawn(command, args, { cwd, env, stdio: ["ignore", "pipe", "pipe"] });
  let exitCode;
  let onExit;
  const exited = new Promise((resolve) => (onExit = resolve));
  child.on("exit", (code, signal) => {
    exitCode = code ?? signal;
    onExit(exitCode);
  });
  child.stderr.pipe(process.stderr, { end: false });
  const url = await withTimeout(
    new Promise((resolve, reject) => {
      let out = "";
      child.on("error", reject);
      child.on("exit", () => reject(new Error("OpenCode stopped before it was ready.")));
      child.stdout.on("data", (chunk) => {
        out += chunk;
        for (const line of out.split("\n").slice(0, -1)) {
          const match = line.replace(ANSI_COLOR, "").match(/server listening on\s+(https?:\/\/\S+)/i);
          if (match) resolve(match[1]);
        }
        out = out.slice(-4096);
      });
    }),
    START_TIMEOUT_MS,
    () => new Error("Timed out waiting for OpenCode to start."),
  ).catch((cause) => {
    child.kill("SIGTERM");
    throw cause;
  });
  child.stdout.resume();
  return {
    url,
    exited,
    stop() {
      if (exitCode !== undefined) return;
      child.kill("SIGTERM");
      setTimeout(() => exitCode === undefined && child.kill("SIGKILL"), 3000).unref();
    },
  };
}

export const tokensOf = (t = {}) => ({ input: t.input ?? 0, output: t.output ?? 0, reasoning: t.reasoning ?? 0, cache: { read: t.cache?.read ?? 0, write: t.cache?.write ?? 0 } });
// T3 Code's context figure: what the last step put in the window, output included.
export const contextUsed = (t) => t.input + t.cache.read + t.cache.write + t.output;

/** What a model picker needs. Settings, headers, body and package are never forwarded: they can hold provider keys. */
export const modelEntry = (m, isDefault) => ({
  id: m.id,
  providerID: m.providerID,
  name: m.name,
  efforts: (m.variants ?? []).map((v) => v.id),
  capabilities: m.capabilities,
  limit: m.limit,
  status: m.status,
  enabled: m.enabled,
  ...(m.family ? { family: m.family } : {}),
  default: isDefault,
});

/** Typed answers for one form field from the text the person gave. Undefined means "not a valid value". */
export function fieldAnswer(field, raw) {
  const text = String(raw);
  switch (field.type) {
    case "multiselect":
      return text.split(",").map((v) => v.trim()).filter(Boolean);
    case "number": {
      const n = Number(text);
      return text.trim() !== "" && Number.isFinite(n) ? n : undefined;
    }
    case "integer": {
      const n = Number(text);
      return text.trim() !== "" && Number.isInteger(n) ? n : undefined;
    }
    case "boolean":
      return /^(true|yes)$/i.test(text.trim()) ? true : /^(false|no)$/i.test(text.trim()) ? false : undefined;
    default:
      return text;
  }
}
