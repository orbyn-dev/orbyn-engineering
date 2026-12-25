import { afterEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure, attachmentBlob, authHeaders, failureFrom, NETWORK_ERROR, request, setSlowRequestHandler, setUnauthorizedHandler } from "./client";

type Call = [string, RequestInit];
type FetchMock = { mock: { calls: unknown[][] } };

const answer = (status: number, body?: string) => vi.fn(async () => new Response(body ?? null, { status }));
const json = (status: number, body: unknown) => answer(status, JSON.stringify(body));
const calls = (fetchMock: FetchMock) => fetchMock.mock.calls as unknown as Call[];
const path = (url: string) => url.replace(/^.*?(?=\/api|\/auth)/, "");

afterEach(() => {
  sessionStorage.clear();
  setUnauthorizedHandler(() => undefined);
  setSlowRequestHandler(() => undefined);
  vi.useRealTimers();
});

describe("authHeaders", () => {
  it("is empty without a session and carries the bearer token with one", () => {
    expect(authHeaders()).toEqual({});
    sessionStorage.setItem("orbyn.token", "abc");
    expect(authHeaders()).toEqual({ Authorization: "Bearer abc" });
  });
});

describe("failureFrom", () => {
  it("names the status when the body is not JSON", async () => {
    const failure = await failureFrom(new Response("<html>", { status: 503 }));
    expect(failure).toMatchObject({ code: "http_503", message: "The server answered 503.", status: 503 });
    expect(failure.detail).toBeUndefined();
  });

  it("keeps the status text when a JSON body has no code", async () => {
    const failure = await failureFrom(new Response(JSON.stringify({ message: "x" }), { status: 400 }));
    expect(failure.code).toBe("http_400");
  });

  it("ignores a JSON array body", async () => {
    const failure = await failureFrom(new Response(JSON.stringify([{ code: "x" }]), { status: 400 }));
    expect(failure.code).toBe("http_400");
  });

  it("keeps the generic message when the body has a code but no message", async () => {
    const failure = await failureFrom(new Response(JSON.stringify({ code: "gone" }), { status: 410 }));
    expect(failure).toMatchObject({ code: "gone", message: "The server answered 410." });
  });
});

describe("request responses", () => {
  it("answers undefined for a 204", async () => {
    vi.stubGlobal("fetch", answer(204));
    await expect(request("POST", "/api/queue/q1/send-now")).resolves.toBeUndefined();
  });

  it("answers undefined for an empty 200 body", async () => {
    vi.stubGlobal("fetch", answer(200, ""));
    await expect(request("GET", "/api/x")).resolves.toBeUndefined();
  });

  it("parses a JSON body and sends the JSON content type only with a body", async () => {
    const fetchMock = json(200, { ok: true });
    vi.stubGlobal("fetch", fetchMock);
    await expect(request("POST", "/api/x", { a: 1 })).resolves.toEqual({ ok: true });
    await request("GET", "/api/x");
    const [first, second] = calls(fetchMock);
    expect(first?.[1].headers).toMatchObject({ "Content-Type": "application/json" });
    expect(first?.[1].body).toBe('{"a":1}');
    expect(second?.[1].headers).not.toHaveProperty("Content-Type");
    expect(second?.[1].body).toBeUndefined();
  });

  it("sends the extra headers a confirmed action asks for", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await request("POST", "/api/x", undefined, undefined, { headers: { "x-nonce": "n1" } });
    expect(calls(fetchMock)[0]?.[1].headers).toMatchObject({ "x-nonce": "n1" });
  });

  it("refuses a path that is not local without sending anything", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await expect(request("GET", "//evil.example/x")).rejects.toMatchObject({ code: NETWORK_ERROR });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe("request failures", () => {
  it("lets an abort through as an abort, not a network failure", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new DOMException("aborted", "AbortError"))));
    await expect(request("GET", "/api/x")).rejects.toMatchObject({ name: "AbortError" });
  });

  it("keeps the unauthorized handler quiet for other statuses", async () => {
    const handler = vi.fn();
    setUnauthorizedHandler(handler);
    vi.stubGlobal("fetch", json(403, { code: "forbidden", message: "No." }));
    await expect(request("GET", "/api/x")).rejects.toMatchObject({ code: "forbidden", status: 403 });
    expect(handler).not.toHaveBeenCalled();
  });

  it("warns once when a request outlasts the slow limit and not when it finishes in time", async () => {
    vi.useFakeTimers();
    const slow = vi.fn();
    setSlowRequestHandler(slow);
    let release: (response: Response) => void = () => undefined;
    vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>((resolve) => { release = resolve; })));
    const pending = request("GET", "/api/x");
    await vi.advanceTimersByTimeAsync(10_001);
    expect(slow).toHaveBeenCalledOnce();
    release(new Response("{}", { status: 200 }));
    await pending;

    slow.mockClear();
    vi.stubGlobal("fetch", json(200, {}));
    await request("GET", "/api/y");
    await vi.advanceTimersByTimeAsync(20_000);
    expect(slow).not.toHaveBeenCalled();
  });
});

describe("shared reads", () => {
  it("lets identical shared reads in flight share one request", async () => {
    let release: (response: Response) => void = () => undefined;
    const fetchMock = vi.fn(() => new Promise<Response>((resolve) => { release = resolve; }));
    vi.stubGlobal("fetch", fetchMock);
    const first = api.info();
    const second = api.info();
    await vi.waitFor(() => expect(fetchMock).toHaveBeenCalled());
    release(new Response(JSON.stringify({ name: "orbyn" }), { status: 200 }));
    await expect(Promise.all([first, second])).resolves.toEqual([{ name: "orbyn" }, { name: "orbyn" }]);
    expect(fetchMock).toHaveBeenCalledOnce();
  });

  it("reads again when the caller asks for a fresh answer", async () => {
    const fetchMock = json(200, { state: "ok" });
    vi.stubGlobal("fetch", fetchMock);
    await Promise.all([api.shell(), api.shell(undefined, true)]);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("attachmentBlob", () => {
  it("returns the bytes and sends the token", async () => {
    sessionStorage.setItem("orbyn.token", "tok");
    const fetchMock = vi.fn(async () => new Response("bytes", { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const blob = await attachmentBlob("a/1");
    expect(await blob.text()).toBe("bytes");
    const [url, init] = calls(fetchMock)[0] as Call;
    expect(path(url)).toBe("/api/attachments/a%2F1/content");
    expect(init.headers).toEqual({ Authorization: "Bearer tok" });
  });

  it("fails with the server's code and tells the shell about a rejected session", async () => {
    const handler = vi.fn();
    setUnauthorizedHandler(handler);
    vi.stubGlobal("fetch", json(401, { code: "unauthorized", message: "No." }));
    await expect(attachmentBlob("a1")).rejects.toMatchObject({ code: "unauthorized", status: 401 });
    expect(handler).toHaveBeenCalledOnce();
  });

  it("fails without telling the shell for other statuses", async () => {
    const handler = vi.fn();
    setUnauthorizedHandler(handler);
    vi.stubGlobal("fetch", json(404, { code: "not_found", message: "Gone." }));
    await expect(attachmentBlob("a1")).rejects.toMatchObject({ code: "not_found" });
    expect(handler).not.toHaveBeenCalled();
  });

  it("reports an unreachable service and passes an abort through", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new TypeError("down"))));
    await expect(attachmentBlob("a1")).rejects.toMatchObject({ code: NETWORK_ERROR, status: 0 });
    vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new DOMException("x", "AbortError"))));
    await expect(attachmentBlob("a1")).rejects.toMatchObject({ name: "AbortError" });
  });
});

describe("uploadAttachment", () => {
  const file = new File(["hello"], "a b.txt", { type: "text/plain" });

  it("posts the file as the body with its own type and returns the stored attachment", async () => {
    const fetchMock = json(200, { id: "att1" });
    vi.stubGlobal("fetch", fetchMock);
    await expect(api.uploadAttachment("t/1", file)).resolves.toEqual({ id: "att1" });
    const [url, init] = calls(fetchMock)[0] as Call;
    expect(path(url)).toBe("/api/threads/t%2F1/attachments?name=a%20b.txt");
    expect(init.method).toBe("POST");
    expect(init.body).toBe(file);
    expect(init.headers).toMatchObject({ "Content-Type": "text/plain" });
  });

  it("falls back to a binary type for a file with none", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await api.uploadAttachment("t1", new File(["x"], "blob"));
    expect(calls(fetchMock)[0]?.[1].headers).toMatchObject({ "Content-Type": "application/octet-stream" });
  });

  it("fails with the server's reason, or as unreachable", async () => {
    vi.stubGlobal("fetch", json(413, { code: "too_large", message: "Too big." }));
    await expect(api.uploadAttachment("t1", file)).rejects.toMatchObject({ code: "too_large", status: 413 });
    vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new TypeError("down"))));
    const failure = await api.uploadAttachment("t1", file).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(ApiFailure);
    expect(failure).toMatchObject({ code: NETWORK_ERROR });
  });
});

describe("api calls", () => {
  const sent = (fetchMock: FetchMock) =>
    calls(fetchMock).map(([url, init]) => [init.method, path(url), init.body === undefined ? undefined : JSON.parse(String(init.body))]);

  it("encodes ids into the path and the right verb", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await api.runTask("a/b");
    await api.removeQueued("q 1");
    await api.removeQueued("q 1", "old prompt");
    await api.editQueued("q 1", "new");
    await api.editQueued("q 1", "new", "old");
    await api.reorderQueue("t/1", "q2", "q1", ["q1", "q2"]);
    await api.reorderQueue("t/1", "q1", null, ["q1", "q2"]);
    await api.cancelRun("r1");
    await api.deleteThread("t/1");
    await api.bringBack("s1");
    expect(sent(fetchMock)).toEqual([
      ["POST", "/api/tasks/a%2Fb/run", undefined],
      ["DELETE", "/api/queue/q%201", undefined],
      ["DELETE", "/api/queue/q%201?expected_prompt_sha256=af7d6b9c88d227363a4e2ce2f928071c9582d90499be1fd273414350195a3b10", undefined],
      ["PATCH", "/api/queue/q%201", { prompt: "new" }],
      ["PATCH", "/api/queue/q%201", { prompt: "new", expected_prompt: "old" }],
      ["POST", "/api/threads/t%2F1/queue/reorder", { id: "q2", before_id: "q1", expected_ids: ["q1", "q2"] }],
      ["POST", "/api/threads/t%2F1/queue/reorder", { id: "q1", before_id: null, expected_ids: ["q1", "q2"] }],
      ["POST", "/api/runs/r1/cancel", undefined],
      ["DELETE", "/api/threads/t%2F1", undefined],
      ["POST", "/api/threads/s1/bring-back", undefined],
    ]);
  });

  it("adds the optional query flags only when asked", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await api.threadTools("t1");
    await api.threadTools("t1", true);
    await api.engineTools("codex", true);
    await api.threadLimits("t1");
    await api.threadLimits("t1", undefined, true);
    await api.engineLimits("codex", true);
    await api.limits(false);
    await api.limits(true);
    await api.models("codex");
    await api.models("codex", undefined, true);
    await api.removeProject("p1", false);
    await api.removeProject("p1", true);
    await api.browse(null);
    await api.browse("/a b");
    expect(sent(fetchMock).map(([, url]) => url)).toEqual([
      "/api/threads/t1/tools",
      "/api/threads/t1/tools?refresh=1",
      "/api/engines/codex/tools?refresh=1",
      "/api/threads/t1/limits",
      "/api/threads/t1/limits?force=true",
      "/api/engines/codex/limits?force=true",
      "/api/limits",
      "/api/limits?force=true",
      "/api/engines/codex/models",
      "/api/engines/codex/models?refresh=true",
      "/api/projects/p1",
      "/api/projects/p1?confirm=true",
      "/api/fs/browse",
      "/api/fs/browse?path=%2Fa%20b",
    ]);
  });

  it("puts repo_id in the file search and the editor and preview bodies only when chosen", async () => {
    const fetchMock = json(200, []);
    vi.stubGlobal("fetch", fetchMock);
    await api.searchFiles("t1", "a&b", true);
    await api.searchFiles("t1", "x", false, undefined, "r 2");
    await api.openPreviewFile("t1", "a.md");
    await api.openPreviewFile("t1", "a.md", "r2");
    expect(sent(fetchMock)).toEqual([
      ["GET", "/api/threads/t1/files/search?q=a%26b&content=true", undefined],
      ["GET", "/api/threads/t1/files/search?q=x&content=false&repo_id=r%202", undefined],
      ["POST", "/api/threads/t1/previews/file", { path: "a.md" }],
      ["POST", "/api/threads/t1/previews/file", { path: "a.md", repo_id: "r2" }],
    ]);
  });

  it("builds the run, steer, create-project and approval bodies from their optional parts", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await api.startRun("t1", "hi");
    await api.startRun("t1", "hi", ["a1"], { model: "m" });
    await api.steer("t1", "go");
    await api.steer("t1", "go", "m1");
    await api.createProject("p");
    await api.createProject("p", "/tmp/p");
    await api.decideApproval("ap1", true, false);
    await api.decideApproval("ap1", false, true, "no");
    expect(sent(fetchMock).map(([, , body]) => body)).toEqual([
      { prompt: "hi" },
      { prompt: "hi", attachment_ids: ["a1"], model: "m" },
      { prompt: "go" },
      { prompt: "go", message_id: "m1" },
      { name: "p", readme: true },
      { name: "p", readme: true, path: "/tmp/p" },
      { allow: true, remember: false },
      { allow: false, remember: true, feedback: "no" },
    ]);
  });

  it("scopes thread lists and updates settings on top of the current ones", async () => {
    const fetchMock = vi.fn(async (_url: string, init?: RequestInit) =>
      new Response(JSON.stringify(init?.method === "PUT" ? { merged: true } : { a: 1 }), { status: 200 }),
    );
    vi.stubGlobal("fetch", fetchMock);
    await api.threads("p 1");
    await api.searchMessages("a b");
    await api.usage(7);
    await api.refreshUsage(30);
    await api.usageScan();
    const result = await api.updateSettings((current) => ({ ...current, background_update_checks: false }));
    expect(result).toEqual({ merged: true });
    expect(sent(fetchMock).map(([method, url]) => `${method} ${url}`)).toEqual([
      "GET /api/threads?project_id=p%201",
      "GET /api/search/messages?q=a%20b&limit=20",
      "GET /api/usage?days=7",
      "POST /api/usage/refresh?days=30",
      "GET /api/usage/scan",
      "GET /api/settings",
      "PUT /api/settings",
    ]);
    expect(JSON.parse(String(calls(fetchMock)[6]?.[1].body))).toEqual({ a: 1, background_update_checks: false });
  });

  it("forks a thread for a rewind point, before it, or as a side chat", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await api.forkThread("t1", "r1");
    await api.forkBefore("t1", "r1");
    await api.startSideChat("t1");
    await api.rewindThread("t1", "r1", true);
    expect(sent(fetchMock).map(([, , body]) => body)).toEqual([
      { run_id: "r1" },
      { run_id: "r1", before: true },
      { side: true },
      { run_id: "r1", restore_files: true },
    ]);
  });

  it("reads, writes, and deletes forge identity rules and project overrides", async () => {
    const fetchMock = json(200, {});
    vi.stubGlobal("fetch", fetchMock);
    await api.forgeIdentityRules();
    await api.upsertForgeIdentityRule({ provider: "github", host: "github.com", scope: "owner", target: "team", account: "blue" });
    await api.deleteForgeIdentityRule("rule/1");
    await api.projectForgeIdentity("p/1");
    await api.projectForgeIdentity("p/1", "r 2");
    await api.setProjectForgeIdentity("p/1", { account: "red", origin_id: "o1" });
    await api.setProjectForgeIdentity("p/1", { account: null }, "r 2");
    expect(sent(fetchMock)).toEqual([
      ["GET", "/api/settings/forge-identities", undefined],
      ["PUT", "/api/settings/forge-identities", { provider: "github", host: "github.com", scope: "owner", target: "team", account: "blue" }],
      ["DELETE", "/api/settings/forge-identities/rule%2F1", undefined],
      ["GET", "/api/projects/p%2F1/forge-identity", undefined],
      ["GET", "/api/projects/p%2F1/forge-identity?repo_id=r%202", undefined],
      ["PUT", "/api/projects/p%2F1/forge-identity", { account: "red", origin_id: "o1" }],
      ["PUT", "/api/projects/p%2F1/forge-identity?repo_id=r%202", { account: null }],
    ]);
  });
});
