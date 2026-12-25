import type { ThreadBotsResponse } from "../../../src/generated/ThreadBotsResponse.ts";

export function botReads(
  method: string,
  path: string,
  searchParams: URLSearchParams | undefined,
  getThread: (id: string) => ThreadBotsResponse,
) {
  if (method === "GET" && path === "/api/crew/threads/bots-summary") {
    const raw = searchParams?.get("ids") ?? "";
    const ids = [...new Set(raw.split(",").map(id => id.trim()).filter(Boolean))];
    if (new TextEncoder().encode(raw).length > 8192 || ids.length > 50) {
      return { status: 400, body: { message: "Too many thread IDs" } };
    }
    const threads = Object.fromEntries(ids.map(id => [id, getThread(id)]));
    return { status: 200, body: structuredClone({ threads }) };
  }

  const botsMatch = /^\/api\/crew\/threads\/([^/]+)\/bots$/.exec(path);
  if (botsMatch && method === "GET") {
    const threadId = decodeURIComponent(botsMatch[1] ?? "");
    return { status: 200, body: structuredClone(getThread(threadId)) };
  }

  return null;
}
