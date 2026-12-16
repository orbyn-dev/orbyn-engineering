import { withTimeout } from "../shared.mjs";
import { basicAuthHeader } from "./external.mjs";
import { stripTrailingSlash } from "./mcpSkills.mjs";
import { LIMITS_TIMEOUT_MS } from "./server.mjs";

const clampPercent = (n) => {
  if (typeof n !== "number" || !Number.isFinite(n)) return 0;
  return Math.max(0, Math.min(100, Math.round(n * 100) / 100));
};

const budgetPercent = (spent, limit) => {
  if (typeof limit !== "number" || !Number.isFinite(limit) || limit <= 0) return 100;
  return clampPercent((Number(spent) / limit) * 100);
};

const isoTime = (value) => {
  if (typeof value === "number" && Number.isFinite(value) && value >= -8.64e15 && value <= 8.64e15) {
    return new Date(value).toISOString();
  }
  if (typeof value === "string" && value.trim().length > 0) {
    const ms = Date.parse(value);
    if (Number.isFinite(ms)) return new Date(ms).toISOString();
  }
  return undefined;
};

/**
 * Parses `/api/experimental/usage/limits` response body into Orbyn's standard
 * `{ checkedAt, windows: [{ id, label, usedPercent, windowMinutes?, resetsAt? }] }` format.
 */
export function parseUsageLimits(body, checkedAt) {
  const data = body?.data;
  if (data === null || data === undefined || typeof data !== "object") {
    return { checkedAt, windows: [] };
  }
  const windows = [];
  const go = data.go;
  if (go && typeof go === "object") {
    for (const [key, label, windowMinutes] of [
      ["rolling", "Go session", 300],
      ["weekly", "Go weekly", 10080],
      ["monthly", "Go monthly", undefined],
    ]) {
      const meter = go[key];
      if (!meter || typeof meter !== "object") continue;
      const resetsAt = isoTime(meter.resetsAt);
      windows.push({
        id: `go_${key}`,
        label,
        usedPercent: meter.limited ? 100 : clampPercent(meter.percent),
        ...(windowMinutes !== undefined ? { windowMinutes } : {}),
        ...(resetsAt !== undefined ? { resetsAt } : {}),
      });
    }
  }

  const budgets = Array.isArray(data.budgets) ? data.budgets : [];
  for (const budget of budgets) {
    if (!budget || typeof budget !== "object") continue;
    const scope = budget.shared || budget.scope === "combined" ? "Shared" : "Individual";
    const suffix = `on the ${scope.toLowerCase()} Console budget`;
    const resetsAt = isoTime(budget.resetsAt);
    const models = Array.isArray(budget.models) ? budget.models : [];

    if (
      budget.per === "model" &&
      budget.coverage === "models" &&
      models.length > 0 &&
      models.every((m) => typeof m?.spent === "number" && Number.isFinite(m.spent))
    ) {
      for (const model of models) {
        windows.push({
          id: `budget_${budget.id}_${model.providerID}_${model.modelID}`,
          label: `${model.name} ${suffix}`,
          usedPercent: budgetPercent(model.spent, budget.limit),
          ...(resetsAt !== undefined ? { resetsAt } : {}),
          modelIds: [`${model.providerID}/${model.modelID}`],
        });
      }
    } else {
      const covered =
        budget.coverage === "all"
          ? "all spend"
          : models.map((m) => m.name).filter(Boolean).join(", ") || "selected models";
      const label =
        budget.per === "model"
          ? `Most used model across ${covered} ${suffix}`
          : budget.coverage === "all"
            ? `${scope} Console budget for all spend`
            : `${covered} ${suffix}`;
      windows.push({
        id: `budget_${budget.id}`,
        label,
        usedPercent: budgetPercent(budget.spent, budget.limit),
        ...(resetsAt !== undefined ? { resetsAt } : {}),
      });
    }
  }

  return { checkedAt, windows };
}

/**
 * Fetches `GET <base>/api/experimental/usage/limits` with optional `location[directory]`,
 * Basic auth, and 5s timeout. Returns `null` on 404/405/HTML.
 */
export async function readUsageLimits({ baseUrl, password, directory, fetchImpl = globalThis.fetch, timeoutMs = LIMITS_TIMEOUT_MS, now = Date.now }) {
  const checkedAt = new Date(now()).toISOString();
  const target = new URL(baseUrl);
  target.pathname = `${target.pathname.replace(/\/+$/, "")}/api/experimental/usage/limits`;
  if (typeof directory === "string" && directory.length > 0) {
    target.searchParams.set("location[directory]", stripTrailingSlash(directory));
  }
  const authorization = basicAuthHeader(password);
  const headers = authorization ? { Authorization: authorization } : undefined;
  const controller = new AbortController();

  try {
    const response = await withTimeout(
      fetchImpl(target.href, { method: "GET", ...(headers ? { headers } : {}), signal: controller.signal }),
      timeoutMs,
      () => {
        controller.abort();
        return new Error("Timed out reading OpenCode usage limits.");
      },
    );
    const contentType = typeof response.headers?.get === "function" ? response.headers.get("content-type") : response.headers?.["content-type"];
    const mediaType = contentType?.split(";")[0]?.trim().toLowerCase();
    if (response.status === 404 || response.status === 405 || (response.status === 200 && mediaType === "text/html")) {
      return null;
    }
    if (response.status < 200 || response.status >= 300) {
      let message = "OpenCode could not read workspace usage.";
      try {
        const errBody = await response.json();
        if (typeof errBody?.message === "string" && errBody.message.trim().length > 0) {
          message = errBody.message.trim();
        }
      } catch {
        // Ignore non-JSON error bodies.
      }
      return { checkedAt, windows: [], unavailable: "probeFailed", message };
    }
    const body = await response.json();
    return parseUsageLimits(body, checkedAt);
  } catch {
    controller.abort();
    return { checkedAt, windows: [], unavailable: "probeFailed", message: "OpenCode could not read workspace usage." };
  }
}
