import { clearChatHints } from "./chatHints.ts";
import { inBackground, inLane, laneFor } from "../lanes.ts";
import { serviceUrl } from "../origin.ts";
import { forgetPersonKey, personKeyHeaders } from "../personKey.ts";
import { forgetSharedReads, sharedKey, sharedRead } from "../singleFlight.ts";
import { readToken } from "../token.ts";

/** A failed request. `code` is the server's stable code, or a local one below. */
export class ApiFailure extends Error {
  readonly code: string;
  readonly status: number;
  /** `already_decided` carries the existing `Approval` here. */
  readonly detail: unknown;

  constructor(code: string, message: string, status: number, detail?: unknown) {
    super(message);
    this.name = "ApiFailure";
    this.code = code;
    this.status = status;
    this.detail = detail;
  }
}

export const NETWORK_ERROR = "network_error";

/** Used by the shell to swap to sign-in when the session stops being accepted. */
let onUnauthorized: () => void = () => undefined;
export function setUnauthorizedHandler(handler: () => void): void {
  onUnauthorized = handler;
}

const SLOW_REQUEST_MS = 10_000;

let onSlowRequest: () => void = () => undefined;
export function setSlowRequestHandler(handler: () => void): void {
  onSlowRequest = handler;
}

export function authHeaders(): Record<string, string> {
  const token = readToken();
  return token ? { Authorization: `Bearer ${token}` } : {};
}

export async function failureFrom(response: Response): Promise<ApiFailure> {
  let code = `http_${response.status}`;
  let message = `The server answered ${response.status}.`;
  let detail: unknown;
  try {
    const body: unknown = await response.json();
    if (isRecord(body) && typeof body.code === "string") {
      code = body.code;
      if (typeof body.message === "string") message = body.message;
      detail = body.detail;
    }
  } catch {
    // Not an ApiError body; the status is all there is.
  }
  return new ApiFailure(code, message, response.status, detail);
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

async function send<T>(
  method: string,
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  extra?: Record<string, string>,
): Promise<T> {
  const unauthorized = onUnauthorized;
  let response: Response;
  // Only a person route asks the shell for the key; every other request is unchanged.
  const person = await personKeyHeaders(method, path);
  try {
    response = await fetch(serviceUrl(path), {
      method,
      credentials: "same-origin",
      signal,
      headers: {
        ...authHeaders(),
        ...extra,
        ...person,
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);
  }
  if (!response.ok) {
    const failure = await failureFrom(response);
    if (response.status === 401 && unauthorized === onUnauthorized) { clearChatHints(); onUnauthorized(); }
    // A key the service refused is stale (it restarted); the next request asks the shell again.
    if (failure.code === "person_required") forgetPersonKey();
    throw failure;
  }
  if (response.status === 204) return undefined as T;
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

/** `foreground`: the visible screen's own read, which never waits in the slow lane. */
export interface RequestOptions {
  priority?: "foreground";
  /** Extra headers, such as the nonce a confirmed account action sends back. */
  headers?: Record<string, string>;
  /**
   * Opt in: identical reads in flight share one request. Set only on reads a screen can start
   * from more than one place at the same moment; a write never joins one.
   */
  share?: boolean;
  /** Never join a read already in flight: the answer decides something, so it must be read now. */
  fresh?: boolean;
}

const unreachable = () => new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);

/**
 * Slow reads queue in their own lane (see `lanes.ts`); everything else goes straight out.
 * A read that opts into sharing joins an identical one in flight (see `singleFlight.ts`), and
 * a write drops those flights so a read made after it never joins one sent before it.
 * The slow-request warning counts queued time.
 */
export function request<T>(
  method: string,
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  options: RequestOptions = {},
): Promise<T> {
  const slow = setTimeout(() => onSlowRequest(), SLOW_REQUEST_MS);
  const lane = options.priority === "foreground" ? "interactive" : laneFor(method, path);
  const background = inBackground();
  const sendInLane = (own: AbortSignal | undefined) =>
    inLane(lane, own, (laned) => send<T>(method, path, body, laned, options.headers), unreachable, background);
  // A write may change what a read in flight answers. Clear when it is sent and again when it
  // settles, so a read awaited after it never joins one sent before or while it ran.
  const write = method !== "GET" && options.share !== true;
  // Stream subscription changes and preference queries are reads, not user mutations.
  const mutation = method !== "GET" && !path.startsWith("/api/stream/") &&
    path !== "/api/settings/preferences/query" && !/^\/api\/threads\/[^/]+\/paths\/resolve$/.test(path);
  if (mutation) clearChatHints();
  let sent: Promise<T>;
  if (options.share === true && options.fresh !== true) {
    sent = sharedRead(sharedKey(method, path, body, options.headers), sendInLane, signal);
  } else {
    if (write) forgetSharedReads();
    sent = sendInLane(signal);
    if (write) sent = sent.finally(() => forgetSharedReads());
  }
  return sent.finally(() => { clearTimeout(slow); if (mutation) clearChatHints(); });
}

/** The bytes a sent message carried. JSON requests can't carry them, so this is separate. */
export async function attachmentBlob(id: string, signal?: AbortSignal): Promise<Blob> {
  const unauthorized = onUnauthorized;
  let response: Response;
  try {
    response = await fetch(serviceUrl(`/api/attachments/${encodeURIComponent(id)}/content`), {
      credentials: "same-origin",
      signal,
      headers: authHeaders(),
    });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);
  }
  if (!response.ok) {
    const failure = await failureFrom(response);
    if (response.status === 401 && unauthorized === onUnauthorized) onUnauthorized();
    throw failure;
  }
  return response.blob();
}
