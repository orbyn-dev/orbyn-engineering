import { afterEach, describe, expect, it, vi } from "vitest";
import { pullsApi, pullsIn } from "./pulls";

afterEach(() => vi.unstubAllGlobals());

const stubUrls = (body = "[]") => {
  const fetchMock = vi.fn(async () => new Response(body, { status: 200 }));
  vi.stubGlobal("fetch", fetchMock);
  return () => (fetchMock.mock.calls as unknown as [string][]).map(([url]) => url);
};

describe("pullsApi.details", () => {
  it("posts the listed rows and whether the refresh was the person's own", async () => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify({ details: [], paused: [] }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const body = { pulls: [{ project_id: "p", number: 3, updated_at: "t" }], fresh: true };
    await expect(pullsApi.details(body)).resolves.toEqual({ details: [], paused: [] });
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toContain("/api/pulls/details");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual(body);
  });
});

describe("pullsIn(...).details", () => {
  it("names the repository on each entry, and sends exactly what it did for the project's own", async () => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify({ details: [], paused: [] }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const body = { pulls: [{ project_id: "p", number: 3, updated_at: "t" }], fresh: false };
    await pullsIn("r2").details(body);
    await pullsIn().details(body);
    const sent = (fetchMock.mock.calls as unknown as [string, RequestInit][]).map(([, init]) => JSON.parse(init.body as string));
    expect(sent[0].pulls).toEqual([{ project_id: "p", repo_id: "r2", number: 3, updated_at: "t" }]);
    expect(sent[1].pulls).toEqual([{ project_id: "p", number: 3, updated_at: "t" }]);
  });
});

describe("a refresh the person pressed", () => {
  it("refreshes file marks and failed checks in the selected repository", async () => {
    const seen = stubUrls();
    await pullsIn("second repo").files("p", 7, undefined, undefined, true);
    await pullsIn("second repo").checks("p", 7, undefined, undefined, true);
    expect(seen()).toEqual([
      "/api/projects/p/pulls/7/files?refresh=1&repo_id=second%20repo",
      "/api/projects/p/pulls/7/checks?refresh=1&repo_id=second%20repo",
    ]);
  });

  it("asks for a real read of the list, the detail and the forges", async () => {
    const seen = stubUrls();
    await pullsApi.list("open", "", undefined, undefined, true);
    await pullsApi.list("open", "", undefined, undefined, false);
    await pullsApi.detail("p", 3, undefined, undefined, true);
    await pullsApi.forges(undefined, true);
    const [forced, plain, detail, forges] = seen();
    expect(forced).toContain("&refresh=1");
    expect(plain).not.toContain("refresh");
    expect(detail).toContain("/pulls/3?refresh=1");
    expect(forges).toContain("/api/forges?rescan=true");
  });
});

describe("a pull request of a project's other repository", () => {
  it("names the repository on every read and write of the pull request, and sends nothing for the project's own", async () => {
    const seen = stubUrls("{}");
    await pullsApi.detail("p", 7, undefined, undefined, false, "r2");
    await pullsApi.detail("p", 7, undefined, undefined, true, "r2");
    await pullsApi.checks("p", 7, undefined, "r2");
    await pullsApi.files("p", 7, undefined, "r2");
    await pullsApi.breakdown("p", 7, undefined, "r2");
    await pullsApi.linkedThreads("p", 7, undefined, "r2");
    await pullsApi.conversation("p", 7, undefined, "r 2");
    await pullsApi.merge("p", 7, { method: "merge", auto: false, delete_branch: false, strip_credits: false }, "r2");
    await pullsApi.projectPulls("p", "", undefined, "r2");
    await pullsApi.detail("p", 7);
    await pullsApi.detail("p", 7, undefined, undefined, true);
    await pullsApi.checks("p", 7);
    expect(seen().map((url) => url.replace(/^.*\/api/, "/api"))).toEqual([
      "/api/projects/p/pulls/7?repo_id=r2",
      "/api/projects/p/pulls/7?refresh=1&repo_id=r2",
      "/api/projects/p/pulls/7/checks?repo_id=r2",
      "/api/projects/p/pulls/7/files?repo_id=r2",
      "/api/projects/p/pulls/7/breakdown?repo_id=r2",
      "/api/projects/p/pulls/7/linked-threads?repo_id=r2",
      "/api/projects/p/pulls/7/comments?repo_id=r%202",
      "/api/projects/p/pulls/7/merge?repo_id=r2",
      "/api/projects/p/pulls?state=open&q=&repo_id=r2",
      "/api/projects/p/pulls/7",
      "/api/projects/p/pulls/7?refresh=1",
      "/api/projects/p/pulls/7/checks",
    ]);
  });
});

describe("pullsApi.creditsSetting", () => {
  const read = async (rows: unknown) => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify(rows), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const value = await pullsApi.creditsSetting("p 1");
    return { value, url: (fetchMock.mock.calls[0] as unknown as [string])[0] };
  };

  it("reads the setting as it applies to the project", async () => {
    const { value, url } = await read([{ key: "remove_agent_credits_on_merge", value: true }]);
    expect(value).toBe(true);
    expect(url).toContain("/api/preferences?project_id=p%201");
  });

  it("says nothing is known when the service does not list it", async () => {
    expect((await read([{ key: "other", value: true }])).value).toBeNull();
    expect((await read([{ key: "remove_agent_credits_on_merge", value: "yes" }])).value).toBeNull();
  });
});

describe("pullsApi.mergeMethodSetting", () => {
  const read = async (rows: unknown) => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify(rows), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const value = await pullsApi.mergeMethodSetting("p 1");
    return { value, url: (fetchMock.mock.calls[0] as unknown as [string])[0] };
  };

  it("reads the method as it applies to the project", async () => {
    const { value, url } = await read([{ key: "pull_request_merge_method", value: "rebase" }]);
    expect(value).toBe("rebase");
    expect(url).toContain("/api/preferences?project_id=p%201");
  });

  it("treats Ask, a missing key and an unknown method as no default", async () => {
    expect((await read([{ key: "pull_request_merge_method", value: "" }])).value).toBeNull();
    expect((await read([{ key: "other", value: "merge" }])).value).toBeNull();
    expect((await read([{ key: "pull_request_merge_method", value: "fast-forward" }])).value).toBeNull();
  });
});

describe("the thread pull request calls and repo_id", () => {
  const calls = () => {
    const fetchMock = vi.fn(async () => new Response("[]", { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    return () => (fetchMock.mock.calls as unknown as [string, RequestInit][]).map(([url, init]) => [init.method, url.replace(/^.*?\/api/, "/api")]);
  };

  it("sends no repo_id when none is given, byte for byte as before", async () => {
    const seen = calls();
    await pullsApi.linked("t 1");
    await pullsApi.refreshLinked("t 1");
    await pullsApi.link("t 1", 4);
    await pullsApi.unlink("t 1", 4);
    await pullsApi.threadReview("t 1", 4, "approve", "ok");
    await pullsApi.threadMerge("t 1", 4, { method: "squash", auto: false, delete_branch: false, strip_credits: false });
    await pullsApi.watches("t 1");
    await pullsApi.watch("t 1", 4);
    await pullsApi.unwatch("t 1", 4);
    expect(seen()).toEqual([
      ["GET", "/api/threads/t%201/pulls"],
      ["POST", "/api/threads/t%201/pulls/refresh"],
      ["POST", "/api/threads/t%201/pulls"],
      ["DELETE", "/api/threads/t%201/pulls/4"],
      ["POST", "/api/threads/t%201/pulls/4/review"],
      ["POST", "/api/threads/t%201/pulls/4/merge"],
      ["GET", "/api/threads/t%201/watches"],
      ["POST", "/api/threads/t%201/pulls/4/watch"],
      ["DELETE", "/api/threads/t%201/pulls/4/watch"],
    ]);
  });

  it("sends the repository as ?repo_id= on each of them", async () => {
    const seen = calls();
    await pullsApi.linked("t", undefined, "r/1");
    await pullsApi.refreshLinked("t", "r/1");
    await pullsApi.link("t", 4, "r/1");
    await pullsApi.unlink("t", 4, "r/1");
    await pullsApi.threadReview("t", 4, "approve", "", "r/1");
    await pullsApi.threadMerge("t", 4, { method: "merge", auto: false, delete_branch: false, strip_credits: false, remove_agent_credits: true }, "r/1");
    await pullsApi.watches("t", undefined, "r/1");
    await pullsApi.watch("t", 4, "r/1");
    await pullsApi.unwatch("t", 4, "r/1");
    expect(seen().map(([, url]) => url)).toEqual([
      "/api/threads/t/pulls?repo_id=r%2F1",
      "/api/threads/t/pulls/refresh?repo_id=r%2F1",
      "/api/threads/t/pulls?repo_id=r%2F1",
      "/api/threads/t/pulls/4?repo_id=r%2F1",
      "/api/threads/t/pulls/4/review?repo_id=r%2F1",
      "/api/threads/t/pulls/4/merge?repo_id=r%2F1",
      "/api/threads/t/watches?repo_id=r%2F1",
      "/api/threads/t/pulls/4/watch?repo_id=r%2F1",
      "/api/threads/t/pulls/4/watch?repo_id=r%2F1",
    ]);
  });
});

it("includes the displayed head on scoped reviews and comments only", async () => {
  const fetchMock = vi.fn(async () => new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", fetchMock);
  await pullsIn("r2", "seen").review("p", 7, "approve", "");
  await pullsIn(undefined, "seen").comment("p", 7, "Looks good");
  await pullsIn().comment("p", 7, "Legacy");
  const sent = fetchMock.mock.calls as unknown as [string, RequestInit][];
  expect(sent[0]![0]).toContain("/review?repo_id=r2");
  expect(sent.map(([, init]) => JSON.parse(init.body as string))).toEqual([
    { event: "approve", body: "", comments: [], expected_head: "seen" },
    { body: "Looks good", expected_head: "seen" },
    { body: "Legacy" },
  ]);
});

it("binds forced and subsequent checks to the displayed head without changing legacy URLs", async () => {
  const fetchMock = vi.fn(async () => new Response("[]", { status: 200 }));
  vi.stubGlobal("fetch", fetchMock);
  const repo = pullsIn("second repo");
  await repo.checks("p", 7, undefined, undefined, true, "seen");
  await repo.checks("p", 7, undefined, undefined, false, "seen");
  await repo.checks("p", 7);
  expect((fetchMock.mock.calls as unknown as [string][]).map(([url]) => url)).toEqual([
    "/api/projects/p/pulls/7/checks?refresh=1&expected_head=seen&repo_id=second%20repo",
    "/api/projects/p/pulls/7/checks?expected_head=seen&repo_id=second%20repo",
    "/api/projects/p/pulls/7/checks?repo_id=second%20repo",
  ]);
});

it("pins file reads and viewed writes in the selected repo and preserves legacy writes", async () => {
  const fetchMock = vi.fn(async (_url: string, _init: RequestInit) => new Response("[]", { status: 200 }));
  vi.stubGlobal("fetch", fetchMock);
  const repo = pullsIn("second repo");
  await repo.files("p", 7, undefined, undefined, true, "seen");
  await repo.files("p", 7, undefined, undefined, false, "seen");
  const scope = { expected_head: "seen", viewed_scope: "opaque" };
  await repo.setViewed("p", 7, ["a.ts"], true, undefined, scope);
  await pullsApi.setViewed("p", 7, ["a.ts"], false);
  expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
    "/api/projects/p/pulls/7/files?refresh=1&expected_head=seen&repo_id=second%20repo",
    "/api/projects/p/pulls/7/files?expected_head=seen&repo_id=second%20repo",
    "/api/projects/p/pulls/7/viewed?repo_id=second%20repo",
    "/api/projects/p/pulls/7/viewed",
  ]);
  expect(fetchMock.mock.calls.slice(2).map(([, init]) => JSON.parse(init.body as string))).toEqual([
    { paths: ["a.ts"], viewed: true, ...scope },
    { paths: ["a.ts"], viewed: false },
  ]);
});

it("reads and changes Azure Boards links only on the selected pull and repository", async () => {
  const calls = vi.fn(async (_url: string, _init: RequestInit) => new Response("{}"));
  vi.stubGlobal("fetch", calls);
  const selected = pullsIn("other repo");
  const change = { id: 318, linked: true, head_sha: "head", scope: "selected" };
  await selected.workItems("p 1", 42);
  await selected.setWorkItem("p 1", 42, change);
  await pullsIn().workItems("p 1", 42);
  const path = "/api/projects/p%201/pulls/42/work-items";
  expect(calls.mock.calls.map(([url, init]) => [url, init.method])).toEqual([
    [path + "?repo_id=other%20repo", "GET"],
    [path + "?repo_id=other%20repo", "POST"],
    [path, "GET"],
  ]);
  expect(JSON.parse(calls.mock.calls[1]![1].body as string)).toEqual(change);
});

describe("pullsApi.projectRepos", () => {
  it("returns empty array on 404 when multi-repo is disabled, but rethrows aborts and server errors", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ code: "not_found", message: "off" }), { status: 404 })));
    await expect(pullsApi.projectRepos("p1")).resolves.toEqual([]);

    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ code: "internal", message: "boom" }), { status: 500 })));
    await expect(pullsApi.projectRepos("p1")).rejects.toMatchObject({ status: 500 });

    const abortErr = new DOMException("Aborted", "AbortError");
    vi.stubGlobal("fetch", vi.fn(async () => { throw abortErr; }));
    await expect(pullsApi.projectRepos("p1")).rejects.toThrow("Aborted");
  });
});
