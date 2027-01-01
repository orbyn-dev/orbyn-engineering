// @vitest-environment node
import { expect, it } from "vitest";
import type { Thread } from "../../../src/api/types.ts";
import { createMockApi } from "../../api.ts";

it("returns 404 not_imported for transcript-imported threads and ordinary threads", () => {
  const api = createMockApi();
  api.reset("transcript-imported");

  const transcript = api.handle("GET", "/api/threads/t-imported/earlier");
  expect(transcript.status).toBe(404);
  expect(transcript.body).toEqual({
    code: "not_imported",
    message: "This thread was not imported from an agent's history.",
  });

  const imported = api.handle("POST", "/api/threads/import?project_id=p-app&engine=claude&name=redirect.orbyn.json", {
    format: "orbyn-transcript",
    version: 1,
    thread: { title: "Imported via dialog", engine: "claude" },
    messages: [{ role: "user", ts: "2026-11-22T10:00:00Z", text: "Hello" }],
  });
  expect(imported.status).toBe(201);
  const createdThread = (imported.body as { thread: Thread }).thread;
  expect(api.handle("GET", `/api/threads/${createdThread.id}/earlier`)).toMatchObject({ status: 404, body: { code: "not_imported" } });

  for (const id of ["t-done", "t-empty"]) {
    expect(api.handle("GET", `/api/threads/${id}/earlier`)).toMatchObject({ status: 404, body: { code: "not_imported" } });
  }
  expect(api.handle("GET", "/api/threads/t-does-not-exist/earlier")).toMatchObject({ status: 404, body: { code: "not_found" } });
});

it("paginates fixture earlier history for provider-imported threads and rejects invalid cursors or engines", () => {
  const api = createMockApi();
  const base = api.threads.find((thread) => thread.id === "t-done")!;
  for (const [id, engine] of [["t-provider-claude", "claude"], ["t-provider-codex", "codex"], ["t-provider-pi", "pi"], ["t-provider-aider", "aider"], ["t-provider-toString", "toString"]] as const) {
    api.threads.push({ ...base, id, engine, imported_at: "2026-11-21T10:00:00Z", source: undefined });
  }

  const first = api.handle("GET", "/api/threads/t-provider-claude/earlier");
  expect(first.status).toBe(200);
  expect(first.body).toMatchObject({ source: "Claude Code", total: 6, imported_at: "2026-11-21T10:00:00Z", next_before: "cursor-1" });
  expect((first.body as { messages: unknown[] }).messages).toHaveLength(5);

  expect(api.handle("GET", "/api/threads/t-provider-claude/earlier?before=cursor-1")).toEqual({
    status: 200,
    body: {
      source: "Claude Code",
      total: 6,
      imported_at: "2026-11-21T10:00:00Z",
      next_before: null,
      messages: [{ role: "user", text: "Earlier still: the first report of the loop." }],
    },
  });

  expect(api.handle("GET", "/api/threads/t-provider-codex/earlier")).toMatchObject({ status: 200, body: { source: "Codex", total: 6 } });
  expect(api.handle("GET", "/api/threads/t-provider-pi/earlier")).toMatchObject({ status: 200, body: { source: "Pi", total: 6 } });
  expect(api.handle("GET", "/api/threads/t-provider-claude/earlier?before=stale")).toMatchObject({ status: 422, body: { code: "bad_cursor" } });
  expect(api.handle("GET", "/api/threads/t-provider-claude/earlier?before=")).toMatchObject({ status: 422, body: { code: "bad_cursor" } });
  expect(api.handle("GET", "/api/threads/t-provider-claude/earlier/extra")).toMatchObject({ status: 404, body: { code: "not_found" } });
  expect(api.handle("GET", "/api/threads/t-provider-aider/earlier")).toMatchObject({ status: 404, body: { code: "not_imported" } });
  expect(api.handle("GET", "/api/threads/t-provider-toString/earlier")).toMatchObject({ status: 404, body: { code: "not_imported" } });
});
