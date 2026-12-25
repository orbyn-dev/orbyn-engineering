import type { ThreadBotsResponse } from "../../../src/generated/ThreadBotsResponse.ts";

export function botReads(
  method: string,
  path: string,
  searchParams: URLSearchParams | undefined,
  getThread: (id: string) => ThreadBotsResponse,
) {
  if (method === "GET" && path === "/api/crew/threads/bot-summary") {
    let ids: unknown;
    try {
      ids = JSON.parse(searchParams?.get("ids") ?? "null");
    } catch {
      return { status: 400, body: { message: "Invalid thread IDs" } };
    }
    if (!Array.isArray(ids) || !ids.length || ids.length > 12 || !ids.every(id => typeof id === "string" && id.trim())) {
      return { status: 400, body: { message: "Expected 1 to 12 thread IDs" } };
    }
    const body = ids.map(id => {
      const { thread_id, state, bots } = getThread(id);
      return { thread_id, state, bots, timestamp: new Date().toISOString() };
    });
    return { status: 200, body: structuredClone(body) };
  }

  const botsMatch = /^\/api\/crew\/threads\/([^/]+)\/bots$/.exec(path);
  if (botsMatch && method === "GET") {
    const threadId = decodeURIComponent(botsMatch[1] ?? "");
    return { status: 200, body: structuredClone(getThread(threadId)) };
  }

  return null;
}
