import { vi } from "vitest";
import type { Approval, Thread } from "../../../../api/types";
import type { ThreadBotsResponse } from "../../../../generated/ThreadBotsResponse";
import type { ThreadPostDecision } from "../../../../generated/ThreadPostDecision";
import type { ThreadPostRequest } from "../../../../generated/ThreadPostRequest";

const encoder = new TextEncoder();

export const noop = (): void => undefined;

export function recordCalls<Args extends unknown[]>() {
  const calls: Args[] = [];
  const fn = (...args: Args): void => {
    calls.push(args);
  };
  return {
    fn,
    calls,
    count: () => calls.length,
    last: () => calls[calls.length - 1],
  };
}

export function recordAsyncCalls<Args extends unknown[]>() {
  const calls: Args[] = [];
  const fn = async (...args: Args): Promise<void> => {
    calls.push(args);
  };
  return {
    fn,
    calls,
    count: () => calls.length,
    last: () => calls[calls.length - 1],
  };
}

export function makeThread(overrides: Partial<Thread> = {}): Thread {
  return {
    id: "t-1",
    project_id: "proj-1",
    title: "Fix bug",
    engine: "claude",
    model: "sonnet-4-6",
    cwd: "/repo",
    worktree: null,
    skill_profile: null,
    scratch: false,
    created_at: "2026-12-08T00:00:00Z",
    updated_at: "2026-12-08T00:00:00Z",
    active_run: null,
    last_run_state: null,
    ...overrides,
  };
}

export function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

export function sseResponse(frames: string[], status = 200): Response {
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const frame of frames) controller.enqueue(encoder.encode(frame));
      controller.close();
    },
  });
  return new Response(stream, {
    status,
    headers: { "Content-Type": "text/event-stream" },
  });
}

type PostReply =
  | ThreadPostDecision
  | { status: number; code: string; message: string }
  | Response;

type BotsHandler =
  | ThreadBotsResponse
  | (() => ThreadBotsResponse | Promise<ThreadBotsResponse>);

type StreamHandler = (threadId: string, init?: RequestInit) => Response | Promise<Response>;

function toPostResponse(reply: PostReply): Response {
  if (reply instanceof Response) return reply;
  if ("status" in reply && "code" in reply) {
    return jsonResponse({ code: reply.code, message: reply.message }, reply.status);
  }
  return jsonResponse(reply);
}

/**
 * Fetch-boundary stand-in for Crew thread routes, approvals, NeedsYou, and SSE streams.
 * Installs itself onto `globalThis.fetch` via `vi.stubGlobal`; `test-setup.ts` restores it.
 */
export class FakeCrewServer {
  readonly channelPosts: Array<{ threadId: string; body: ThreadPostRequest }> = [];
  readonly stoppedBots: Array<{ threadId: string; botId: string }> = [];
  readonly stoppedAll: string[] = [];
  readonly cancelledRuns: string[] = [];
  approvalsReads = 0;
  needsYouReads = 0;

  private readonly botsByThread = new Map<string, BotsHandler>();
  private readonly postQueue: PostReply[] = [];
  private defaultPostReply: PostReply | null = null;
  private readonly stopBotByKey = new Map<string, ThreadBotsResponse>();
  private readonly stopAllByThread = new Map<string, ThreadBotsResponse>();
  private streamHandler: StreamHandler | null = null;
  private pendingApprovals: Approval[] = [];

  constructor() {
    vi.stubGlobal("fetch", (input: string | URL | Request, init?: RequestInit) =>
      this.handle(input, init),
    );
  }

  setThreadBots(threadId: string, value: BotsHandler): this {
    this.botsByThread.set(threadId, value);
    return this;
  }

  queueChannelPost(...replies: PostReply[]): this {
    this.postQueue.push(...replies);
    return this;
  }

  setDefaultChannelPost(reply: PostReply): this {
    this.defaultPostReply = reply;
    return this;
  }

  setStopBot(threadId: string, botId: string, response: ThreadBotsResponse): this {
    this.stopBotByKey.set(`${threadId}:${botId}`, response);
    return this;
  }

  setStopAll(threadId: string, response: ThreadBotsResponse): this {
    this.stopAllByThread.set(threadId, response);
    return this;
  }

  setChannelStream(handler: StreamHandler): this {
    this.streamHandler = handler;
    return this;
  }

  setPendingApprovals(approvals: Approval[]): this {
    this.pendingApprovals = approvals;
    return this;
  }

  private async handle(
    input: string | URL | Request,
    init?: RequestInit,
  ): Promise<Response> {
    const raw =
      typeof input === "string"
        ? input
        : input instanceof URL
          ? input.toString()
          : input.url;
    const url = new URL(raw, "http://localhost");
    const method = (init?.method ?? "GET").toUpperCase();
    const path = url.pathname;

    if (path === "/api/stream") {
      return new Response(null, { status: 404 });
    }

    if (path === "/api/approvals" && url.searchParams.get("state") === "pending") {
      this.approvalsReads += 1;
      return jsonResponse(this.pendingApprovals);
    }

    if (path === "/api/crew/needs-you") {
      this.needsYouReads += 1;
      return jsonResponse({ items: [] });
    }

    const cancelMatch = /^\/api\/runs\/([^/]+)\/cancel$/.exec(path);
    if (method === "POST" && cancelMatch) {
      this.cancelledRuns.push(decodeURIComponent(cancelMatch[1]!));
      return new Response(null, { status: 204 });
    }

    const streamMatch = /^\/api\/crew\/threads\/([^/]+)\/channel\/stream$/.exec(path);
    if (method === "GET" && streamMatch) {
      const threadId = decodeURIComponent(streamMatch[1]!);
      if (this.streamHandler) return this.streamHandler(threadId, init);
      return new Response(null, { status: 404 });
    }

    const botsMatch = /^\/api\/crew\/threads\/([^/]+)\/bots$/.exec(path);
    if (method === "GET" && botsMatch) {
      const threadId = decodeURIComponent(botsMatch[1]!);
      const entry = this.botsByThread.get(threadId);
      if (!entry) {
        return jsonResponse({ thread_id: threadId, state: "idle", bots: [] });
      }
      const resolved = typeof entry === "function" ? await entry() : entry;
      return jsonResponse(resolved);
    }

    const postMatch = /^\/api\/crew\/threads\/([^/]+)\/channel\/post$/.exec(path);
    if (method === "POST" && postMatch) {
      const threadId = decodeURIComponent(postMatch[1]!);
      const body = JSON.parse(String(init?.body ?? "{}")) as ThreadPostRequest;
      this.channelPosts.push({ threadId, body });
      const next = this.postQueue.shift() ?? this.defaultPostReply;
      if (next) return toPostResponse(next);
      return jsonResponse({
        thread_id: threadId,
        state: "idle",
        target: { kind: "cos_direct" },
        llm_routing_calls: 0,
        stale_reasons: [],
        delegated_bots: [],
      } satisfies ThreadPostDecision);
    }

    const stopBotMatch = /^\/api\/crew\/threads\/([^/]+)\/bots\/([^/]+)\/stop$/.exec(path);
    if (method === "POST" && stopBotMatch) {
      const threadId = decodeURIComponent(stopBotMatch[1]!);
      const botId = decodeURIComponent(stopBotMatch[2]!);
      this.stoppedBots.push({ threadId, botId });
      const preset = this.stopBotByKey.get(`${threadId}:${botId}`);
      return jsonResponse(
        preset ?? { thread_id: threadId, state: "idle", bots: [] },
      );
    }

    const stopAllMatch = /^\/api\/crew\/threads\/([^/]+)\/stop-all$/.exec(path);
    if (method === "POST" && stopAllMatch) {
      const threadId = decodeURIComponent(stopAllMatch[1]!);
      this.stoppedAll.push(threadId);
      const preset = this.stopAllByThread.get(threadId);
      return jsonResponse(
        preset ?? { thread_id: threadId, state: "idle", bots: [] },
      );
    }

    // Profile hydration & secondary NeedsYou endpoints degrade gracefully on 404.
    if (path.startsWith("/api/crew/")) {
      return new Response(null, { status: 404 });
    }

    return new Response(null, { status: 404 });
  }
}
