import { api } from "../../../api/client";
import { afterEach, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { botTabId, DRAFT_LAYOUT, useUi } from "../../../product/state/ui";
import { navigate, parseRoute } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import { clearInitialThreadModes, getRememberedThreadMode, rememberInitialThreadMode } from "../../thread";
import { createDelivery, listDestinations, openDelivery, openDestination, watchDelivery, type Destination } from "./index";

const target: Destination = { id: "test", kind: "solo", projectId: "p", threadId: "t", preferred: true,
  label: "Project › Thread", notice: "", engine: "codex", model: "vision" };
const shots = ["one", "two"].map((name) => ({
  file: new File([name], name, { type: "image/png" }),
  source: { kind: "snap_shot", captured_at: "now", app_name: "App", window_title: "Window", accessible_text: "private" },
}));
const attempt = (destination = target) => createDelivery(destination, "Question", shots, false, () => true);

function service({ busy = false, trusted = true, image = true, lost = false, held = false, retryStatus = 0, removeBot = false, empty = false } = {}) {
  const thread = { id: "t", project_id: "p", engine: "codex", model: "vision", active_run: busy ? { id: "other" } : null };
  const calls: { path: string; headers: Headers; body: string }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    const route = path.split("?")[0]!;
    if (init.method !== "GET") calls.push({ path: route, headers: new Headers(init.headers), body: String(init.body) });
    if (route === "/api/threads" && init.method === "GET") return Response.json(empty ? [] : [thread]);
    if (route === "/api/projects/p/thread-modes") return Response.json({ t: "team" });
    if (route.endsWith("/profile")) return Response.json({ state: "ready", project_id: "p", default_thread_mode: "team",
      roster: removeBot && calls.some((c) => c.path.endsWith("/source")) ? [] : [{ id: "bot", enabled: true, name: "Builder", provider: "codex", model: "vision" }] });
    if (route.endsWith("/bots/bot/attachments")) return Response.json({ supported: true, kinds: ["image"],
      max_count: 5, max_image_bytes: 50, max_total_bytes: 100 });
    if (route.endsWith("/bots/bot/messages")) return Response.json({ message: { status: "queued" } });
    if (route.endsWith("/channel/post")) return Response.json({ thread_id: "t", target: { kind: "cos_direct" } });
    if (route === "/api/projects") return Response.json([{ id: "p", name: "Project", trusted }]);
    if (route === "/api/engines") return Response.json(empty ? [] : [{ id: "codex", installed: true }]);
    if (route.endsWith("/models")) return Response.json({ models: [{ id: "vision", input_modalities: image ? ["image"] : ["text"] }] });
    if (route.endsWith("/attachments")) return Response.json({ id: path.split("=")[1] });
    if (route.endsWith("/source") || init.method === "DELETE") return new Response(null, { status: 204 });
    if (route.endsWith("/approvals") || (route.endsWith("/queue") && init.method === "GET")) return Response.json(held ? [{ held }] : []);
    if (route.endsWith("/runs") || route.endsWith("/queue")) {
      if (lost) { lost = false; throw new TypeError("lost"); }
      if (retryStatus) return Response.json({ code: "refused" }, { status: retryStatus });
      return Response.json({ id: "receipt" });
    }
    if (route === "/api/threads/t" || route === "/api/threads") return Response.json(thread);
    throw new Error(path);
  });
  return calls;
}

afterEach(() => {
  clearInitialThreadModes();
  vi.restoreAllMocks();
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
  const writesBeforeRetry = calls.length;
  const live = await api.thread("t");
  vi.spyOn(api, "thread").mockResolvedValueOnce({ ...live, model: "other" });
  await expect(delivery.send()).rejects.toMatchObject({ code: "destination_changed" });
  expect(delivery.uncertain).toBe(true);
  expect(calls).toHaveLength(writesBeforeRetry);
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
  expect(calls.some((c) => c.path.endsWith("/channel/post"))).toBe(false);
  expect(calls.at(-1)!.headers.get("X-Orbyn-Expected-Mode")).toBe("team");
});

it("creates a Solo thread only on send and never makes Crew the default", async () => {
  useConnection.setState({ crewPreview: true });
  const calls = service();
  const [row] = await listDestinations();
  expect(row).toMatchObject({ kind: "new", preferred: false });
  expect(calls).toEqual([]);
  await attempt(row).send();
  expect(calls[0]!.path).toBe("/api/threads");
  expect(JSON.parse(calls.find((c) => c.path.endsWith("/channel/post"))!.body)).toMatchObject({ mode: "solo", text: "" });
  expect(calls.at(-1)!.headers.get("X-Orbyn-Expected-Mode")).toBe("solo");
});

it("shows only the matching answer and never borrows one for a queue entry", async () => {
  const items = ["ours", "later"].map((runId) => ({ kind: "message" as const, role: "assistant", runId, text: runId,
    done: true, key: runId, ts: "now", seq: 1 }));
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items, runs: { ours: { startedAt: "then", endedAt: "now", outcome: "success" } } } } });
  const signal = new AbortController().signal;
  await expect(watchDelivery({ threadId: "t", runId: "ours", queued: false }, signal)).resolves.toMatchObject({ message: "ours" });
  await expect(watchDelivery({ threadId: "t", queued: true }, signal)).resolves.toMatchObject({ status: "Queued" });
});

it.each([401, 403, 409, 422, 408, 503])("does not interpret a replay error as refusal of the first attempt (%i)", async (retryStatus) => {
  const calls = service({ lost: true, retryStatus });
  const delivery = attempt();
  await expect(delivery.send()).rejects.toMatchObject({ status: 0 });
  await expect(delivery.send()).rejects.toMatchObject({ status: retryStatus });
  expect(delivery.uncertain).toBe(true);
  expect(calls.filter((c) => c.path.startsWith("/api/attachments/") && !c.path.endsWith("/source"))
    .map((c) => c.path)).toEqual([]);
});

it("rejects a bot removed during upload without posting a direct message", async () => {
  useConnection.setState({ crewPreview: true });
  const calls = service({ removeBot: true });
  const rows = await listDestinations();
  await expect(attempt(rows[2]).send()).rejects.toMatchObject({ status: 409 });
  expect(calls.some((c) => c.path.endsWith("/messages"))).toBe(false);
  expect(calls.slice(-2).map((c) => c.path)).toEqual(["/api/attachments/one", "/api/attachments/two"]);
});

it("explains why a project with no provider cannot receive an image", async () => {
  const calls = service({ empty: true });
  const [row] = await listDestinations();
  expect(row).toMatchObject({ kind: "new", reason: "Connect this engine before sending." });
  await expect(attempt(row).send()).rejects.toMatchObject({ status: 409 });
  expect(calls).toEqual([]);
});

it("queues on a busy Crew conversation without changing its mode", async () => {
  useConnection.setState({ crewPreview: true });
  const calls = service({ busy: true });
  const rows = await listDestinations();
  await expect(attempt(rows[1]).send()).resolves.toMatchObject({ queued: true });
  expect(calls.some((c) => c.path.endsWith("/channel/post"))).toBe(false);
  expect(calls.at(-1)!.headers.get("X-Orbyn-Expected-Mode")).toBe("team");
});

it("can confirm an expired delivery without original files or a live picker", async () => {
  const calls = service({ lost: true });
  let alive = true;
  const delivery = createDelivery(target, "Question", shots, false, () => alive);
  await expect(delivery.send()).rejects.toMatchObject({ status: 0 });
  alive = false;
  const detached = delivery.detachReplay()!;
  expect(delivery.detachReplay()).toBeUndefined();
  expect(detached.uncertain).toBe(true);
  const [one, two] = await Promise.all([detached.send(() => true), detached.send(() => true)]);
  expect(one).toEqual(two);
  expect(one.runId).toBe("receipt");
  expect(detached.uncertain).toBe(false);
  await expect(detached.send(() => true)).rejects.toThrow("Already delivered");
  expect(calls.filter((c) => c.path.endsWith("/attachments"))).toHaveLength(2);
  const writes = calls.filter((c) => c.path.endsWith("/runs"));
  expect(writes).toHaveLength(2);
  expect(writes[0]!.body).toBe(writes[1]!.body);
  expect(writes[0]!.headers.get("Idempotency-Key")).toBe(writes[1]!.headers.get("Idempotency-Key"));
});

it("checks the reviewed model again before replay even after expiry", async () => {
  service({ lost: true });
  const delivery = attempt();
  await expect(delivery.send()).rejects.toMatchObject({ status: 0 });
  const detached = delivery.detachReplay()!;
  const changed = service({ image: false });
  await expect(detached.send(() => true)).rejects.toMatchObject({ status: 409 });
  expect(detached.uncertain).toBe(true);
  expect(changed).toEqual([]);
});

it("cancels detached retry before the request if a destination check outlives the session", async () => {
  const calls = service({ lost: true });
  const delivery = attempt();
  await expect(delivery.send()).rejects.toMatchObject({ status: 0 });
  const detached = delivery.detachReplay()!;
  let current = true;
  const sending = detached.send(() => current);
  current = false;
  await expect(sending).rejects.toMatchObject({ status: 409 });
  expect(calls.filter((call) => call.path.endsWith("/runs"))).toHaveLength(1);
});

it("reads the saved mode again across windows and ignores a conflicting local choice or project default", async () => {
  useConnection.setState({ crewPreview: true });
  const calls = service();
  const modes = vi.spyOn(api, "projectThreadModes").mockResolvedValueOnce({ t: "solo" }).mockResolvedValueOnce({ t: "team" });
  rememberInitialThreadMode("t", "team");
  expect((await listDestinations())[1]).toMatchObject({ kind: "solo", label: expect.stringMatching(/ · Solo$/) });
  rememberInitialThreadMode("t", "solo");
  expect((await listDestinations())[1]).toMatchObject({ kind: "channel", preferred: false, label: expect.stringMatching(/ · Crew$/) });
  expect(modes.mock.calls).toEqual([["p", ["t"]], ["p", ["t"]]]);
  expect(calls).toEqual([]);
});

it("blocks an unset mode under preview and only permits confirmed unset Solo when preview is off", async () => {
  const calls = service();
  useConnection.setState({ crewPreview: true });
  const modes = vi.spyOn(api, "projectThreadModes").mockResolvedValue({ t: null });
  const [, unset] = await listDestinations();
  expect(unset).toMatchObject({ reason: expect.stringContaining("set its mode"), preferred: false });
  expect(unset!.label).not.toMatch(/Crew|Solo/);
  await expect(attempt(unset).send()).rejects.toMatchObject({ status: 409 });
  useConnection.setState({ crewPreview: false });
  expect((await listDestinations())[1]).toMatchObject({ kind: "solo", reason: undefined });
  modes.mockResolvedValueOnce({}).mockRejectedValueOnce(new Error("offline"));
  for (let i = 0; i < 2; i++) {
    const [, missing] = await listDestinations();
    expect(missing!.reason).toMatch(/verify/);
    await expect(attempt(missing).send()).rejects.toMatchObject({ status: 409 });
  }
  expect(calls).toEqual([]);
});

it("limits each lookup to 64 IDs and keeps later pages available when one fails", async () => {
  service();
  const threads = Array.from({ length: 65 }, (_, i) => ({ id: String(i), project_id: "p", engine: "codex", model: "vision" }));
  vi.spyOn(api, "allThreads").mockResolvedValue(threads as Awaited<ReturnType<typeof api.allThreads>>);
  const modes = vi.spyOn(api, "projectThreadModes").mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({ "64": "solo" });
  const rows = await listDestinations();
  expect(modes.mock.calls.map(([, ids]) => ids.length)).toEqual([64, 1]);
  expect(rows[1]!.reason).toMatch(/verify/);
  expect(rows.at(-1)).toMatchObject({ threadId: "64", kind: "solo", reason: undefined });
});

it.each(["solo", "channel"] as const)("opens a %s draft with the reviewed mode, regardless of the local default", async (kind) => {
  const calls = service();
  useConnection.setState({ crewPreview: true });
  const mode = kind === "solo" ? "solo" : "team";
  rememberInitialThreadMode("t", mode === "team" ? "solo" : "team");
  vi.spyOn(api, "projectThreadModes").mockResolvedValue({ t: mode });
  const recipient = await openDestination({ ...target, kind }, () => true);
  expect(recipient).toEqual({ projectId: "p", threadId: "t", mode, engine: "codex", model: "vision" });
  expect(getRememberedThreadMode("t")).toBe(mode);
  expect(calls).toEqual([]);
});

it("refuses offline, changed and cancelled handoffs and never opens a bot or new chat as a thread draft", async () => {
  service();
  useConnection.setState({ crewPreview: true });
  await expect(openDestination(target, () => true)).rejects.toThrow(/mode/);
  const modes = vi.spyOn(api, "projectThreadModes").mockRejectedValueOnce(new Error("offline")).mockResolvedValue({ t: "solo" });
  await expect(openDestination(target, () => true)).rejects.toThrow("offline");
  await expect(openDestination(target, () => false)).rejects.toThrow();
  await expect(openDestination({ ...target, kind: "bot", botId: "bot" }, () => true)).rejects.toThrow();
  await expect(openDestination({ ...target, kind: "new" }, () => true)).rejects.toThrow();
  expect(modes).toHaveBeenCalledTimes(2);
  expect(getRememberedThreadMode("t")).toBeNull();
});

it.each([
  ["failed", "context_length_exceeded", "Failed", true],
  ["failed", "context_overflow", "Failed", true],
  ["failed", null, "Failed", false],
  ["cancelled", "context_length_exceeded", "Stopped", false],
] as const)("reports %s with code %s without exposing provider text", async (outcome, code, error, overflow) => {
  const items = ["ours", "other"].map((runId) => ({ kind: "notice" as const, tone: "error" as const,
    runId, text: "private context overflow", code: runId === "ours" ? code : "context_length_exceeded", key: runId, ts: "now", seq: 1 }));
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items, runs: { ours: { startedAt: "then", endedAt: "now", outcome } } } } });
  const result = await watchDelivery({ threadId: "t", runId: "ours", queued: false }, new AbortController().signal);
  expect(result).toMatchObject({ phase: "reply", status: error });
  expect(result.message.includes("larger context window")).toBe(overflow);
  expect(JSON.stringify(result)).not.toContain("private");
});

it("distinguishes a queued bot message and a completed run with no answer", async () => {
  const signal = new AbortController().signal;
  expect(await watchDelivery({ threadId: "t", botId: "b", queued: true }, signal)).toMatchObject({ status: "Queued" });
  useThreadLogs.setState({ logs: { t: { ...emptyLog, runs: { r: { startedAt: "then", endedAt: "now", outcome: "success" } } } } });
  expect(await watchDelivery({ threadId: "t", runId: "r", queued: false }, signal)).toMatchObject({ status: "Completed" });
});

const overflowText = "Message and attachments (~8219 tokens) exceed this model's context window (8192 tokens). Shorten the message or choose a larger-context model.";
it.each([overflowText, overflowText.replace("'", "’"), "private " + overflowText, overflowText + " private"])(
  "only recognizes a complete Core context rejection (%#)", async (text) => {
    const items = [{ kind: "notice" as const, tone: "error" as const, runId: "r", code: "engine_failed", text, key: "n", ts: "now", seq: 1 }];
    useThreadLogs.setState({ logs: { t: { ...emptyLog, items, runs: { r: { startedAt: "then", endedAt: "now", outcome: "failed" } } } } });
    const result = await watchDelivery({ threadId: "t", runId: "r", queued: false }, new AbortController().signal);
    expect(result.status).toBe("Failed");
    expect(result.message.includes("larger context window")).toBe(!text.includes("private"));
    expect(result.message).not.toMatch(/8219|private/);
  },
);

it.each(["draft", "other", "same"])("opens the queued bot on the destination layout from %s", async (source) => {
  service();
  const saved = useUi.getState();
  const hash = window.location.hash;
  try {
    const prior = source === "draft" ? DRAFT_LAYOUT : source === "same" ? "t" : "other";
    navigate(source === "draft" ? { name: "home" } : { name: "thread", id: prior });
    saved.setLayoutKey("t");
    saved.closeAllPanelTabs();
    saved.setLayoutKey(prior);
    await openDelivery({ threadId: "t", botId: "builder", queued: true });
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "thread", id: "t" });
    saved.setLayoutKey("t"); // Shell layout effect
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: botTabId("builder") });
    if (prior !== "t") {
      saved.setLayoutKey(prior);
      expect(useUi.getState().panelTabOrder).not.toContain(botTabId("builder"));
    }
  } finally {
    useUi.setState(saved, true);
    window.location.hash = hash;
  }
});

it("does not redirect or open the bot when another conversation wins the lookup race", async () => {
  service();
  const hash = window.location.hash;
  const open = vi.spyOn(useUi.getState(), "openPanelTab");
  try {
    navigate({ name: "home" });
    const pending = openDelivery({ threadId: "t", botId: "builder", queued: true });
    navigate({ name: "thread", id: "other" });
    await expect(pending).rejects.toThrow("Conversation changed");
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "thread", id: "other" });
    expect(open).not.toHaveBeenCalled();
  } finally {
    window.location.hash = hash;
  }
});
