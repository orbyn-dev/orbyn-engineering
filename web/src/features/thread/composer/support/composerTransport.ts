import { vi } from "vitest";
import type {
  EngineModels,
  Mentions,
  PullRequest,
  QueuedMessage,
  Run,
  SlashCommand,
  Thread,
} from "../../../../api/types";

export interface RecordedRequest {
  method: string;
  path: string;
  pathname: string;
  search: string;
  body: unknown;
}

export type RouteMatcher = string | RegExp;
export type RouteHandler = (req: RecordedRequest) => Response | Promise<Response>;

export interface DeferredResponse {
  resolveJson: (data: unknown, status?: number) => void;
  resolveEmpty: (status?: number) => void;
  resolveError: (code: string, message: string, status: number) => void;
  rejectNetwork: (message?: string) => void;
}

export interface ComposerTransportOptions {
  threads?: Record<string, Thread>;
  run?: Run;
  queue?: QueuedMessage[];
  mentions?: Mentions;
  commands?: SlashCommand[];
  pulls?: PullRequest[];
  models?: Record<string, EngineModels>;
}

export interface ComposerTransport {
  threads: Record<string, Thread>;
  run: Run;
  queue: QueuedMessage[];
  mentions: Mentions;
  commands: SlashCommand[];
  pulls: PullRequest[];
  models: Record<string, EngineModels>;
  readonly requests: RecordedRequest[];
  requestsFor: (method: string, matcher: RouteMatcher) => RecordedRequest[];
  lastRequest: (method: string, matcher: RouteMatcher) => RecordedRequest | undefined;
  handle: (method: string, matcher: RouteMatcher, handler: RouteHandler) => void;
  handleOnce: (method: string, matcher: RouteMatcher, handler: RouteHandler) => void;
  fail: (method: string, matcher: RouteMatcher, status: number, code: string, message?: string) => void;
  failOnce: (method: string, matcher: RouteMatcher, status: number, code: string, message?: string) => void;
  defer: (method: string, matcher: RouteMatcher) => DeferredResponse;
}

export const jsonResponse = (data: unknown, status = 200): Response =>
  new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json" } });

export const emptyResponse = (status = 204): Response => new Response(null, { status });

export const errorResponse = (code: string, message: string, status: number): Response =>
  jsonResponse({ code, message }, status);

const matchesRoute = (matcher: RouteMatcher, pathname: string): boolean =>
  typeof matcher === "string" ? pathname === matcher : matcher.test(pathname);

function parseBody(raw: BodyInit | null | undefined): unknown {
  if (typeof raw !== "string") return raw ?? undefined;
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return raw;
  }
}

interface Entry {
  method: string;
  matcher: RouteMatcher;
  handler: RouteHandler;
}

export function installComposerTransport(options: ComposerTransportOptions = {}): ComposerTransport {
  const requests: RecordedRequest[] = [];
  const handlers: Entry[] = [];
  const onceHandlers: Entry[] = [];
  let attachmentSeq = 0;

  const transport: ComposerTransport = {
    threads: { ...options.threads },
    run: options.run ?? ({ id: "r1" } as Run),
    queue: options.queue ? [...options.queue] : [],
    mentions: options.mentions ?? { skills: [], files: [], threads: [] },
    commands: options.commands ? [...options.commands] : [],
    pulls: options.pulls ? [...options.pulls] : [],
    models: { ...options.models },
    requests,
    requestsFor: (method, matcher) => {
      const upper = method.toUpperCase();
      return requests.filter((req) => req.method === upper && matchesRoute(matcher, req.pathname));
    },
    lastRequest: (method, matcher) => {
      const list = transport.requestsFor(method, matcher);
      return list[list.length - 1];
    },
    handle: (method, matcher, handler) => {
      handlers.push({ method: method.toUpperCase(), matcher, handler });
    },
    handleOnce: (method, matcher, handler) => {
      onceHandlers.push({ method: method.toUpperCase(), matcher, handler });
    },
    fail: (method, matcher, status, code, message = "No.") => {
      transport.handle(method, matcher, () => errorResponse(code, message, status));
    },
    failOnce: (method, matcher, status, code, message = "No.") => {
      transport.handleOnce(method, matcher, () => errorResponse(code, message, status));
    },
    defer: (method, matcher) => {
      let resolve!: (response: Response) => void;
      let reject!: (reason: Error) => void;
      const pending = new Promise<Response>((res, rej) => {
        resolve = res;
        reject = rej;
      });
      transport.handleOnce(method, matcher, () => pending);
      return {
        resolveJson: (data, status = 200) => resolve(jsonResponse(data, status)),
        resolveEmpty: (status = 204) => resolve(emptyResponse(status)),
        resolveError: (code, message, status) => resolve(errorResponse(code, message, status)),
        rejectNetwork: (message = "Offline") => reject(new TypeError(message)),
      };
    },
  };

  function defaultRoute(req: RecordedRequest, searchParams: URLSearchParams): Response {
    const { method, pathname } = req;

    const queueMatch = pathname.match(/^\/api\/threads\/([^/]+)\/queue$/);
    if (queueMatch) {
      const threadId = decodeURIComponent(queueMatch[1]!);
      if (method === "GET") return jsonResponse(transport.queue);
      if (method === "POST") {
        const body = (req.body ?? {}) as { prompt?: string; attachment_ids?: string[] };
        return jsonResponse({
          id: "q1",
          thread_id: threadId,
          prompt: body.prompt ?? "",
          attachment_ids: body.attachment_ids ?? [],
          held: false,
          created_at: "",
        });
      }
    }

    if (method === "POST" && /^\/api\/threads\/[^/]+\/queue\/reorder$/.test(pathname)) {
      const body = (req.body ?? {}) as { id?: string; before_id?: string | null; expected_ids?: string[] };
      const currentIds = transport.queue.map((item) => item.id);
      if (
        !body.id ||
        !Array.isArray(body.expected_ids) ||
        body.expected_ids.length !== currentIds.length ||
        body.expected_ids.some((entry, idx) => entry !== currentIds[idx])
      ) {
        return errorResponse("stale", "The queue changed. Refresh it and try again.", 409);
      }
      const from = transport.queue.findIndex((item) => item.id === body.id);
      const before = body.before_id == null
        ? transport.queue.length
        : transport.queue.findIndex((item) => item.id === body.before_id);
      if (from === -1 || before === -1) {
        return errorResponse("stale", "The queue changed. Refresh it and try again.", 409);
      }
      const to = before > from ? before - 1 : before;
      const affected = transport.queue.slice(Math.min(from, to), Math.max(from, to) + 1);
      if (affected.some((item) => item.held)) {
        return errorResponse("stale", "Only waiting prompts can move. Held, priority and Crew items stay in place.", 409);
      }
      const next = [...transport.queue];
      const [moved] = next.splice(from, 1);
      next.splice(to, 0, moved!);
      transport.queue = next;
      return jsonResponse(next);
    }

    if (method === "DELETE" && /^\/api\/queue\/[^/]+$/.test(pathname)) return emptyResponse(204);
    if (method === "POST" && /^\/api\/threads\/[^/]+\/runs$/.test(pathname)) return jsonResponse(transport.run);
    if (method === "POST" && /^\/api\/runs\/[^/]+\/cancel$/.test(pathname)) return emptyResponse(204);
    if (method === "POST" && /^\/api\/threads\/[^/]+\/steer$/.test(pathname)) {
      return jsonResponse({ message_id: "steer-message", state: "delivered" });
    }
    if (method === "GET" && /^\/api\/threads\/[^/]+\/mentions$/.test(pathname)) return jsonResponse(transport.mentions);
    if (method === "GET" && /^\/api\/threads\/[^/]+\/commands$/.test(pathname)) return jsonResponse(transport.commands);

    if (method === "POST" && /^\/api\/threads\/[^/]+\/attachments$/.test(pathname)) {
      attachmentSeq += 1;
      return jsonResponse({ id: `a${attachmentSeq}`, name: searchParams.get("name") ?? "file" });
    }

    const threadMatch = pathname.match(/^\/api\/threads\/([^/]+)$/);
    if (threadMatch && (method === "GET" || method === "PATCH")) {
      const id = decodeURIComponent(threadMatch[1]!);
      return jsonResponse(transport.threads[id] ?? { id });
    }

    if (method === "GET" && /^\/api\/projects\/[^/]+\/pulls$/.test(pathname)) return jsonResponse(transport.pulls);

    const modelsMatch = pathname.match(/^\/api\/engines\/([^/]+)\/models$/);
    if (method === "GET" && modelsMatch) {
      const engine = decodeURIComponent(modelsMatch[1]!);
      const catalog = transport.models[engine];
      return catalog ? jsonResponse(catalog) : errorResponse("not_found", "Not found", 404);
    }

    if (method === "POST" && /^\/api\/approvals\/[^/]+\/decide$/.test(pathname)) return jsonResponse({});
    if (method === "POST" && /^\/api\/threads\/[^/]+\/send-without-approvals$/.test(pathname)) {
      return errorResponse("not_implemented", "Not available.", 501);
    }

    return errorResponse("not_found", "Not found", 404);
  }

  vi.stubGlobal("fetch", async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const url = new URL(rawUrl, "http://orbyn.test");
    const method = (init?.method ?? "GET").toUpperCase();
    const req: RecordedRequest = {
      method,
      path: `${url.pathname}${url.search}`,
      pathname: url.pathname,
      search: url.search,
      body: parseBody(init?.body),
    };
    requests.push(req);

    const onceIndex = onceHandlers.findIndex((entry) => entry.method === method && matchesRoute(entry.matcher, url.pathname));
    if (onceIndex !== -1) {
      const [entry] = onceHandlers.splice(onceIndex, 1);
      return entry!.handler(req);
    }

    for (let i = handlers.length - 1; i >= 0; i -= 1) {
      const entry = handlers[i]!;
      if (entry.method === method && matchesRoute(entry.matcher, url.pathname)) {
        return entry.handler(req);
      }
    }

    return defaultRoute(req, url.searchParams);
  });

  return transport;
}
