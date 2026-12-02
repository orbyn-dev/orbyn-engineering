import { expect, test } from "@playwright/test";
import { settled, startProject, type Service } from "./service";

/** R14: the orchestration reads (turn and thread diff, item, search, search stream) against the real service and the protocol double. */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());

test("items, empty diffs, search and the search stream answer for a settled thread", async () => {
  test.setTimeout(120_000);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Orchestration reads" });
  const run = await service.api<{ id: string }>("POST", `/api/threads/${thread.id}/runs`, { prompt: "[scene:timeline] reads" });
  await settled(service, thread.id);

  // Items: newest first, each with its kind and raw body; one item reads by its id and an unknown id is a 404.
  const items = await service.api<{ item_id: string; run_id: string; kind: string; exit_code: number | null }[]>("GET", `/api/threads/${thread.id}/items`);
  expect(items.map((item) => item.item_id)).toEqual(["final", "w1", "f1", "c2", "c1", "note", "rs1"]);
  expect(items.every((item) => item.run_id === run.id)).toBe(true);
  expect(items.find((item) => item.item_id === "c2")).toMatchObject({ kind: "commandExecution", exit_code: 1 });
  const one = await service.api<{ item_id: string; kind: string; raw: { changes: { path: string }[] } }>("GET", `/api/threads/${thread.id}/items/f1`);
  expect(one).toMatchObject({ item_id: "f1", kind: "fileChange" });
  expect(one.raw.changes.map((change) => change.path)).toEqual(["src/a.ts", "src/b.ts"]);
  await expect(service.api("GET", `/api/threads/${thread.id}/items/nope`)).rejects.toThrow(/404/);

  // The turn and thread diffs come from the checkout, not from the engine's notification: this run changed no file there.
  expect(await service.api("GET", `/api/threads/${thread.id}/diff?scope=turn&run=${run.id}`)).toEqual([]);
  expect(await service.api("GET", `/api/threads/${thread.id}/diff?scope=thread`)).toEqual([]);

  // Search finds the final message in this thread, in no other, and the stream sends the same hit.
  const search = await service.api<{ hits: { thread_id: string; message_id: string; role: string; snippet: string }[]; words: string[] }>("GET", `/api/search/messages?q=done&thread_id=${thread.id}`);
  expect(search.words).toEqual(["done"]);
  expect(search.hits.map((hit) => [hit.thread_id, hit.message_id, hit.role, hit.snippet])).toEqual([[thread.id, "final", "assistant", "All **done**."]]);
  const none = await service.api<{ hits: unknown[] }>("GET", `/api/search/messages?q=done&project_id=${projectId}&thread_id=other`);
  expect(none.hits).toEqual([]);
  const token = new URL(service.page).searchParams.get("token");
  const response = await fetch(`${service.url}/api/search/messages/events?q=done&thread_id=${thread.id}`, { headers: { Authorization: `Bearer ${token}` } });
  expect(response.status).toBe(200);
  expect(response.headers.get("content-type")).toContain("text/event-stream");
  const text = await response.text();
  expect(text).toContain(thread.id);
  expect(text).toContain("All **done**.");
});
