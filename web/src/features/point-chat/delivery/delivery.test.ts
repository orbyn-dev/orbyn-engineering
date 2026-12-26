import { afterEach, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import { createDelivery, listDestinations, watchDelivery, type Destination } from "./index";

const target: Destination = { id: "test", kind: "solo", projectId: "p", threadId: "t", preferred: true,
  label: "Project › Thread", notice: "", engine: "codex", model: "vision" };
const shots = ["one", "two"].map((name) => ({
  file: new File([name], name, { type: "image/png" }),
  source: { kind: "snap_shot", captured_at: "now", app_name: "App", window_title: "Window", accessible_text: "private" },
}));
const attempt = (destination = target) => createDelivery(destination, "Question", shots, false, () => true);

function service({ busy = false, trusted = true, image = true, lost = false, held = false } = {}) {
  const thread = { id: "t", project_id: "p", engine: "codex", model: "vision", active_run: busy ? { id: "other" } : null };
  const calls: { path: string; headers: Headers; body: string }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    const route = path.split("?")[0]!;
    if (init.method !== "GET") calls.push({ path: route, headers: new Headers(init.headers), body: String(init.body) });
    if (route === "/api/threads" && init.method === "GET") return Response.json([thread]);
    if (route.endsWith("/profile")) return Response.json({ state: "ready", project_id: "p", default_thread_mode: "team",
      roster: [{ id: "bot", enabled: true, name: "Builder", provider: "codex", model: "vision" }] });
    if (route.endsWith("/bots/bot/attachments")) return Response.json({ supported: true, kinds: ["image"],
      max_count: 5, max_image_bytes: 50, max_total_bytes: 100 });
    if (route.endsWith("/bots/bot/messages")) return Response.json({ message: { status: "queued" } });
    if (route.endsWith("/channel/post")) return Response.json({ thread_id: "t", target: { kind: "cos_direct" } });
    if (route === "/api/projects") return Response.json([{ id: "p", name: "Project", trusted }]);
    if (route === "/api/engines") return Response.json([{ id: "codex", installed: true }]);
    if (route.endsWith("/models")) return Response.json({ models: [{ id: "vision", input_modalities: image ? ["image"] : ["text"] }] });
    if (route.endsWith("/attachments")) return Response.json({ id: path.split("=")[1] });
    if (route.endsWith("/source") || init.method === "DELETE") return new Response(null, { status: 204 });
    if (route.endsWith("/approvals") || (route.endsWith("/queue") && init.method === "GET")) return Response.json(held ? [{ held }] : []);
    if (route.endsWith("/runs") || route.endsWith("/queue")) {
      if (lost) { lost = false; throw new TypeError("lost"); }
      return Response.json({ id: "receipt" });
    }
    if (route === "/api/threads/t" || route === "/api/threads") return Response.json(thread);
    throw new Error(path);
  });
  return calls;
}

afterEach(() => {
  vi.unstubAllGlobals();
  useWorkspace.setState(useWorkspace.getInitialState());
  useThreadLogs.setState({ logs: {} });
  useConnection.setState({ crewPreview: false });
});

it.each([true, false])("replays only the same reviewed admission after a lost response, busy=%s", async (busy) => {
  const calls = service({ busy, lost: true });
  const delivery = attempt();
  await expect(delivery.send()).rejects.toMatchObject({ status: 0 });
  expect(delivery.uncertain).toBe(true);
  const receipt = await delivery.send();
  expect(receipt).toEqual(busy ? { threadId: "t", queued: true } : { threadId: "t", queued: false, runId: "receipt" });
  expect(calls.filter((c) => c.path.endsWith("/attachments"))).toHaveLength(2);
  expect(JSON.stringify(calls)).not.toContain("private");
  const route = busy ? "/queue" : "/runs";
  const writes = calls.filter((c) => c.path.endsWith(route));
  expect(writes).toHaveLength(2);
  expect(writes[0]!.body).toBe(writes[1]!.body);
  expect(JSON.parse(writes[0]!.body)).toEqual({ prompt: "Question", attachment_ids: ["one", "two"] });
  const key = writes[0]!.headers.get("Idempotency-Key");
  expect(key).toBeTruthy();
  expect(writes[1]!.headers.get("Idempotency-Key")).toBe(key);
  expect(writes[1]!.headers.get("X-Orbyn-Expected-Mode")).toBe("solo");
  await attempt().send();
  expect(calls.at(-1)!.headers.get("Idempotency-Key")).not.toBe(key);
});

it.each([{ trusted: false }, { image: false }])("blocks lost access or image support before upload", async (options) => {
  const calls = service(options);
  await expect(attempt().send()).rejects.toMatchObject({ status: 409 });
  expect(calls).toEqual([]);
});

it("cleans up both uploads when a paused queue prevents admission", async () => {
  const calls = service({ held: true });
  await expect(attempt().send()).rejects.toThrow(/paused/);
  expect(calls.slice(-2).map((c) => c.path)).toEqual(["/api/attachments/one", "/api/attachments/two"]);
});

it("keeps Crew explicit and sends to one chosen audience only", async () => {
  useConnection.setState({ crewPreview: true });
  const calls = service();
  const rows = await listDestinations();
  expect(rows.map((r) => r.kind)).toEqual(["new", "channel", "bot"]);
  expect(rows.some((r) => r.preferred)).toBe(false);
  await expect(attempt(rows[2]).send()).resolves.toMatchObject({ botId: "bot", queued: true });
  expect(calls.at(-1)!.path).toBe("/api/crew/threads/t/bots/bot/messages");
  expect(calls.some((c) => c.path.endsWith("/runs"))).toBe(false);
  await attempt(rows[1]).send();
  expect(calls.at(-2)!.path).toBe("/api/crew/threads/t/channel/post");
  expect(calls.at(-1)!.headers.get("X-Orbyn-Expected-Mode")).toBe("team");
});

it("creates a Solo thread only on send and never makes Crew the default", async () => {
  const calls = service();
  const [row] = await listDestinations();
  expect(row).toMatchObject({ kind: "new", preferred: false });
  expect(calls).toEqual([]);
  await attempt(row).send();
  expect(calls[0]!.path).toBe("/api/threads");
});

it("shows only the matching answer and never borrows one for a queue entry", async () => {
  const items = ["ours", "later"].map((runId) => ({ kind: "message" as const, role: "assistant", runId, text: runId,
    done: true, key: runId, ts: "now", seq: 1 }));
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items, runs: { ours: { startedAt: "then", endedAt: "now", outcome: "success" } } } } });
  const signal = new AbortController().signal;
  await expect(watchDelivery({ threadId: "t", runId: "ours", queued: false }, signal)).resolves.toMatchObject({ message: "ours" });
  await expect(watchDelivery({ threadId: "t", queued: true }, signal)).resolves.toMatchObject({ message: expect.stringMatching(/Queued/) });
});
