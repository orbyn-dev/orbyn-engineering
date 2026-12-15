import { afterEach, describe, expect, it, vi } from "vitest";
import { pullsApi, pullsIn } from "./pulls";

interface Call {
  method: string | undefined;
  url: string;
  body: unknown;
}

const stub = (reply: unknown = {}) => {
  const fetchMock = vi.fn(async () => new Response(JSON.stringify(reply), { status: 200 }));
  vi.stubGlobal("fetch", fetchMock);
  const seen = (): Call[] =>
    (fetchMock.mock.calls as unknown as [string, RequestInit][]).map(([url, init]) => ({
      method: init.method,
      url: url.replace(/^.*?\/api/, "/api"),
      body: init.body === undefined ? undefined : (JSON.parse(String(init.body)) as unknown),
    }));
  return seen;
};

afterEach(() => vi.unstubAllGlobals());

describe("the pull request resources", () => {
  it("reads each one from its project route", async () => {
    const seen = stub([]);
    await pullsApi.checks("p 1", 7);
    await pullsApi.timeline("p 1", 7);
    await pullsApi.files("p 1", 7);
    await pullsApi.breakdown("p 1", 7);
    await pullsApi.linkedThreads("p 1", 7);
    await pullsApi.revisions("p 1", 7);
    await pullsApi.commitFiles("p 1", "a/b c");
    await pullsApi.conversation("p 1", 7);
    await pullsApi.guide("p 1", 7);
    await pullsApi.reviewerCandidates("p 1");
    await pullsApi.labelCandidates("p 1");
    await pullsApi.stack("p 1", 7);
    await pullsApi.projectPulls("p 1", "open bug");
    expect(seen()).toEqual([
      { method: "GET", url: "/api/projects/p%201/pulls/7/checks", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/timeline", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/files", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/breakdown", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/linked-threads", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/revisions", body: undefined },
      { method: "GET", url: "/api/projects/p%201/commits/a%2Fb%20c/files", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/comments", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/guide", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/reviewers", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/labels", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/stack", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls?state=open&q=open%20bug", body: undefined },
    ]);
  });

  it("writes each one to its project route with the payload it means", async () => {
    const seen = stub();
    await pullsApi.comment("p 1", 7, "hello");
    await pullsApi.comment("p 1", 7, "a reply", "c 1");
    await pullsApi.editComment("p 1", 7, "c/1", "review", "edited");
    await pullsApi.react("p 1", 7, "c/1", "review", "+1");
    await pullsApi.resolve("p 1", 7, "t/1", true);
    await pullsApi.review("p 1", 7, "approve", "ok");
    await pullsApi.review("p 1", 7, "request_changes", "no", [{ path: "a.ts", line: 3, body: "x" }]);
    await pullsApi.update("p 1", 7, { title: "New" });
    await pullsApi.merge("p 1", 7, { method: "squash", auto: false, delete_branch: true, strip_credits: false });
    await pullsApi.action("p 1", 7, "close");
    await pullsApi.work("p 1", 7, "claude");
    await pullsApi.writeGuide("p 1", 7, "claude");
    await pullsApi.askAboutStop("p 1", 7, "claude", 2);
    await pullsApi.checkout("p 1", 7, true);
    await pullsApi.setViewed("p 1", 7, ["a.ts"], true);
    await pullsApi.setReviewers("p 1", 7, ["sam"], ["riley"]);
    await pullsApi.setLabels("p 1", 7, ["bug"], []);
    await pullsApi.approveWorkflow("p 1", 9911);
    await pullsApi.closeMany("p 1", [7, 8]);
    await pullsApi.stackAction("p 1", 7, "merge");
    await pullsApi.stackAction("p 1", 7, "merge", "squash");
    expect(seen()).toEqual([
      { method: "POST", url: "/api/projects/p%201/pulls/7/comments", body: { body: "hello" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/comments", body: { body: "a reply", reply_to: "c 1" } },
      { method: "PATCH", url: "/api/projects/p%201/pulls/7/comments/c%2F1", body: { kind: "review", body: "edited" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/comments/c%2F1/react", body: { kind: "review", content: "+1" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/threads/t%2F1/resolve", body: { resolved: true } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/review", body: { event: "approve", body: "ok", comments: [] } },
      {
        method: "POST",
        url: "/api/projects/p%201/pulls/7/review",
        body: { event: "request_changes", body: "no", comments: [{ path: "a.ts", line: 3, body: "x" }] },
      },
      { method: "PATCH", url: "/api/projects/p%201/pulls/7", body: { title: "New" } },
      {
        method: "POST",
        url: "/api/projects/p%201/pulls/7/merge",
        body: { method: "squash", auto: false, delete_branch: true, strip_credits: false },
      },
      { method: "POST", url: "/api/projects/p%201/pulls/7/action", body: { action: "close" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/work", body: { engine: "claude" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/guide", body: { engine: "claude" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/guide/ask", body: { engine: "claude", stop: 2 } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/checkout", body: { worktree: true } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/viewed", body: { paths: ["a.ts"], viewed: true } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/reviewers", body: { add: ["sam"], remove: ["riley"] } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/labels", body: { add: ["bug"], remove: [] } },
      { method: "POST", url: "/api/projects/p%201/workflows/9911/approve", body: undefined },
      { method: "POST", url: "/api/projects/p%201/pulls/close", body: { numbers: [7, 8] } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/stack", body: { action: "merge" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/stack", body: { action: "merge", method: "squash" } },
    ]);
  });

  it("reads the list, the detail and the forges, with a forced read when asked", async () => {
    const seen = stub({ pulls: [], failed: [] });
    await pullsApi.list("open", "q&a");
    await pullsApi.list("closed", "", undefined, { priority: "foreground" }, true);
    await pullsApi.detail("p 1", 7);
    await pullsApi.detail("p 1", 7, undefined, undefined, true);
    await pullsApi.forges();
    await pullsApi.forges(undefined, true);
    await pullsApi.details({ pulls: [{ project_id: "p", number: 7, updated_at: "t" }], fresh: true });
    expect(seen()).toEqual([
      { method: "GET", url: "/api/pulls?state=open&q=q%26a", body: undefined },
      { method: "GET", url: "/api/pulls?state=closed&q=&refresh=1", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7?refresh=1", body: undefined },
      { method: "GET", url: "/api/forges", body: undefined },
      { method: "GET", url: "/api/forges?rescan=true", body: undefined },
      {
        method: "POST",
        url: "/api/pulls/details",
        body: { pulls: [{ project_id: "p", number: 7, updated_at: "t" }], fresh: true },
      },
    ]);
  });

  it("reads the credits and merge method settings as the project applies them", async () => {
    const seen = stub([
      { key: "remove_agent_credits_on_merge", value: true },
      { key: "pull_request_merge_method", value: "squash" },
      { key: "other", value: "ignored" },
    ]);
    await expect(pullsApi.creditsSetting("p 1")).resolves.toBe(true);
    await expect(pullsApi.mergeMethodSetting("p 1")).resolves.toBe("squash");
    expect(seen()).toEqual([
      { method: "GET", url: "/api/preferences?project_id=p%201", body: undefined },
      { method: "GET", url: "/api/preferences?project_id=p%201", body: undefined },
    ]);
  });

  it("keeps the reviewed head separate from repository scope on both routes", async () => {
    const seen = stub([]);
    await pullsIn("r/1").review("p", 4, "approve", "", [], undefined, "abc");
    await pullsApi.threadReview("t", 4, "approve", "", "r/1", "abc");
    expect(seen()).toEqual(["projects/p", "threads/t"].map((scope) => ({
      method: "POST", url: `/api/${scope}/pulls/4/review?repo_id=r%2F1`,
      body: { event: "approve", body: "", comments: [], expected_head: "abc" },
    })));
  });

  it("sends the thread pull request calls with and without a repository", async () => {
    const seen = stub([]);
    await pullsApi.linked("t 1");
    await pullsApi.linked("t 1", undefined, "r/1");
    await pullsApi.refreshLinked("t 1");
    await pullsApi.refreshLinked("t 1", "r/1");
    await pullsApi.link("t 1", 4);
    await pullsApi.link("t 1", 4, "r/1");
    await pullsApi.unlink("t 1", 4);
    await pullsApi.unlink("t 1", 4, "r/1");
    await pullsApi.threadReview("t 1", 4, "approve", "ok");
    await pullsApi.threadReview("t 1", 4, "approve", "ok", "r/1");
    await pullsApi.threadMerge("t 1", 4, { method: "squash", auto: false, delete_branch: false, strip_credits: false });
    await pullsApi.threadMerge("t 1", 4, { method: "merge", auto: false, delete_branch: false, strip_credits: false }, "r/1");
    await pullsApi.watches("t 1");
    await pullsApi.watches("t 1", undefined, "r/1");
    await pullsApi.watch("t 1", 4);
    await pullsApi.watch("t 1", 4, "r/1");
    await pullsApi.unwatch("t 1", 4);
    await pullsApi.unwatch("t 1", 4, "r/1");
    expect(seen().map(({ method, url }) => [method, url])).toEqual([
      ["GET", "/api/threads/t%201/pulls"],
      ["GET", "/api/threads/t%201/pulls?repo_id=r%2F1"],
      ["POST", "/api/threads/t%201/pulls/refresh"],
      ["POST", "/api/threads/t%201/pulls/refresh?repo_id=r%2F1"],
      ["POST", "/api/threads/t%201/pulls"],
      ["POST", "/api/threads/t%201/pulls?repo_id=r%2F1"],
      ["DELETE", "/api/threads/t%201/pulls/4"],
      ["DELETE", "/api/threads/t%201/pulls/4?repo_id=r%2F1"],
      ["POST", "/api/threads/t%201/pulls/4/review"],
      ["POST", "/api/threads/t%201/pulls/4/review?repo_id=r%2F1"],
      ["POST", "/api/threads/t%201/pulls/4/merge"],
      ["POST", "/api/threads/t%201/pulls/4/merge?repo_id=r%2F1"],
      ["GET", "/api/threads/t%201/watches"],
      ["GET", "/api/threads/t%201/watches?repo_id=r%2F1"],
      ["POST", "/api/threads/t%201/pulls/4/watch"],
      ["POST", "/api/threads/t%201/pulls/4/watch?repo_id=r%2F1"],
      ["DELETE", "/api/threads/t%201/pulls/4/watch"],
      ["DELETE", "/api/threads/t%201/pulls/4/watch?repo_id=r%2F1"],
    ]);
  });
});

describe("the review guide and Work on this of a second repository", () => {
  it("name the repository on every call and send nothing extra for the project's own", async () => {
    const seen = stub({});
    const second = pullsIn("r 2");
    await second.guide("p 1", 7);
    await second.writeGuide("p 1", 7, "claude");
    await second.askAboutStop("p 1", 7, "claude", 2);
    await second.work("p 1", 7, "claude");
    await second.files("p 1", 7);
    await second.setViewed("p 1", 7, ["a.ts"], true);
    await pullsIn().guide("p 1", 7);
    await pullsIn().files("p 1", 7);
    await pullsIn().setViewed("p 1", 7, ["a.ts"], false);
    expect(seen()).toEqual([
      { method: "GET", url: "/api/projects/p%201/pulls/7/guide?repo_id=r%202", body: undefined },
      { method: "POST", url: "/api/projects/p%201/pulls/7/guide?repo_id=r%202", body: { engine: "claude" } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/guide/ask?repo_id=r%202", body: { engine: "claude", stop: 2 } },
      { method: "POST", url: "/api/projects/p%201/pulls/7/work?repo_id=r%202", body: { engine: "claude" } },
      { method: "GET", url: "/api/projects/p%201/pulls/7/files?repo_id=r%202", body: undefined },
      { method: "POST", url: "/api/projects/p%201/pulls/7/viewed?repo_id=r%202", body: { paths: ["a.ts"], viewed: true } },
      { method: "GET", url: "/api/projects/p%201/pulls/7/guide", body: undefined },
      { method: "GET", url: "/api/projects/p%201/pulls/7/files", body: undefined },
      { method: "POST", url: "/api/projects/p%201/pulls/7/viewed", body: { paths: ["a.ts"], viewed: false } },
    ]);
  });
});
