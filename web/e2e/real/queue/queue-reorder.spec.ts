import { expect, test } from "@playwright/test";
import type { QueuedMessage } from "../../../src/generated/QueuedMessage";
import type { Thread } from "../../../src/generated/Thread";
import type { ThreadMessage } from "../../../src/generated/ThreadMessage";
import { startProject } from "../service";

test("moving the eighth prompt to second survives reconnect and a stale reorder after dequeue", async ({ request }) => {
  test.setTimeout(120_000);
  // The attachment on item eight reserves 4,096 tokens, beyond the fake engine's default 1,000.
  const { service, projectId } = await startProject({ fakeEngines: true, env: { ORBYN_FAKE_LARGE_CONTEXT: "1" } });
  try {
    const { id } = await service.api<Thread>("POST", "/api/threads", {
      project_id: projectId, engine: "codex", title: "Queue order",
    });
    const base = `/api/threads/${id}`;
    const queue = `${base}/queue`;
    const reorder = `${queue}/reorder`;
    const thread = () => service.api<Thread>("GET", base);
    const read = () => service.api<QueuedMessage[]>("GET", queue);
    const token = new URL(service.page).searchParams.get("token");
    const headers = { Authorization: `Bearer ${token}` };
    const active = "current [hang]";
    await service.api("POST", `${base}/runs`, { prompt: active });
    await expect.poll(async () => (await thread()).active_run?.state, { timeout: 15_000 }).toBe("running");
    const initial = (await thread()).active_run!.id;

    const upload = await fetch(`${service.url}${base}/attachments?name=note.txt`, {
      method: "POST", headers: { ...headers, "Content-Type": "text/plain" }, body: "synthetic note",
    });
    expect(upload.status).toBe(201);
    const attachment = await upload.json() as { id: string };
    const rows: QueuedMessage[] = [];
    for (let index = 1; index <= 8; index++) {
      rows.push(await service.api<QueuedMessage>("POST", queue, {
        prompt: index === 1 ? "item 1 [hang]" : `item ${index}`,
        attachment_ids: index === 8 ? [attachment.id] : [],
      }));
    }
    expect(await read()).toEqual(rows);
    const ids = (items: QueuedMessage[]) => items.map((item) => item.id);
    const expected = [rows[0]!, rows[7]!, ...rows.slice(1, 7)];
    const moved = await service.api<QueuedMessage[]>("POST", reorder, {
      id: rows[7]!.id, before_id: rows[1]!.id, expected_ids: ids(rows),
    });
    expect(moved).toEqual(expected);

    // A separate HTTP client knows only the thread URL, with no local queue state.
    const fresh = await request.get(service.url + queue, { headers });
    expect(fresh.status()).toBe(200);
    expect(await fresh.json()).toEqual(expected);
    expect(moved[1]!.attachment_ids).toEqual([attachment.id]);
    expect((await thread()).active_run).toMatchObject({ id: initial, state: "running" });

    // Release the original turn. Item one holds the engine while the old client
    // moves two still-present IDs using the now obsolete eight-item order.
    const release = (prompt: string) => service.api<{ state: string }>("POST", `${base}/steer`, { prompt });
    expect((await release("finish current")).state).toBe("delivered");
    await expect.poll(async () => {
      const run = (await thread()).active_run;
      return run?.id !== initial && run?.state === "running";
    }, { timeout: 20_000 }).toBe(true);
    expect(await read()).toEqual(expected.slice(1));
    const stale = await request.post(service.url + reorder, {
      headers, data: { id: rows[6]!.id, before_id: rows[7]!.id, expected_ids: ids(expected) },
    });
    expect(stale.status()).toBe(409);
    expect(await read()).toEqual(expected.slice(1));
    expect((await release("finish first")).state).toBe("delivered");

    await expect.poll(async () => {
      const audit = await service.api<{ action: string }[]>("GET", `/api/audit?thread_id=${id}&limit=200`);
      const current = await thread();
      return [audit.filter((row) => row.action === "run.admit").length, current.active_run, current.last_run_state];
    }, { timeout: 60_000 }).toEqual([9, null, "completed"]);
    expect(await read()).toEqual([]);
    const messages = await service.api<ThreadMessage[]>("GET", `${base}/messages?limit=100`);
    expect(messages.filter((message) => message.role === "user").map((message) => message.text)).toEqual([
      active, "finish current", expected[0]!.prompt, "finish first", ...expected.slice(1).map((item) => item.prompt),
    ]);
  } finally {
    await service.stop();
  }
});
