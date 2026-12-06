import { request } from "./client";
import type { RedactionLedger } from "../generated/RedactionLedger";
import type { RedactionSettings } from "../generated/RedactionSettings";

const listeners = new Set<(settings: RedactionSettings) => void>();

/** Reads Settings › Secrets. */
export function readSecrets(signal?: AbortSignal) {
  return request<RedactionSettings>("GET", "/api/settings/secrets", undefined, signal);
}

/** Reads the read-only redaction ledger (Crew ledger and redaction settings changes). */
export function readRedactionLedger(
  options: { threadId?: string; limit?: number; offset?: number } = {},
  signal?: AbortSignal,
) {
  const params = new URLSearchParams();
  if (options.threadId !== undefined) params.set("thread_id", options.threadId);
  if (options.limit !== undefined) params.set("limit", String(options.limit));
  if (options.offset !== undefined) params.set("offset", String(options.offset));
  const qs = params.toString();
  return request<RedactionLedger>(
    "GET",
    qs ? `/api/settings/secrets/ledger?${qs}` : "/api/settings/secrets/ledger",
    undefined,
    signal,
  );
}

/** Subscribes to in-tab updates when Settings › Secrets changes. */
export function onRedactionChange(listener: (settings: RedactionSettings) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Notifies mounted listeners of an updated RedactionSettings snapshot. */
export function notifyRedactionChanged(settings: RedactionSettings): void {
  for (const listener of listeners) listener(settings);
}
