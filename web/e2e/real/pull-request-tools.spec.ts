import { expect, test } from "@playwright/test";
import { startProject, settled, type PullFixture, type Service } from "./service";

/**
 * N25: the pull request tools an engine calls over MCP, through the real service and its stand-in `gh`. The fake engine makes
 * the call a prompt names (`[mcp-call:tool]{args}[/mcp-call]`) with the thread's own MCP token; what the tool answered is the
 * run's tool-result message. Read tools answer from the forge; a write tool is refused in a supervised thread and, once the
 * thread may act, runs its `gh` calls and writes its audit row.
 */

const fixtures: PullFixture[] = [
  { number: 12, title: "Add retry to sync", headRefName: "feat-retry", author: { login: "ada" }, body: "Retries the sync job." },
  { number: 14, title: "Fix typo", headRefName: "fix-typo", author: { login: "grace" }, state: "MERGED" },
];

let service: Service;
let projectId = "";

test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true, forge: fixtures })); });
test.afterAll(() => service.stop());

async function call(threadId: string, tool: string, args: Record<string, unknown>) {
  const before = (await service.api<{ role: string; text: string }[]>("GET", `/api/threads/${threadId}/messages`)).length;
  await service.api("POST", `/api/threads/${threadId}/runs`, { prompt: `[mcp-call:${tool}]${JSON.stringify(args)}[/mcp-call]` });
  await settled(service, threadId);
  const messages = await service.api<{ role: string; text: string }[]>("GET", `/api/threads/${threadId}/messages`);
  return messages.slice(before).filter((message) => message.role === "assistant").map((message) => message.text).join("\n");
}

test("the pull request tools read the forge, and a write needs the thread's permission", async () => {
  test.setTimeout(150_000);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Pull tools" });
  await service.api("PATCH", `/api/threads/${thread.id}`, { permission_mode: "supervised" });

  const listed = await call(thread.id, "orbyn_pull_request_list", { state: "all" });
  expect(listed).toContain("tool error=false");
  expect(listed).toContain("Add retry to sync");
  expect(listed).toContain("Fix typo");

  const read = await call(thread.id, "orbyn_pull_request_read", { number: 12 });
  expect(read).toContain("tool error=false");
  expect(read).toContain("Retries the sync job.");

  const checks = await call(thread.id, "orbyn_pull_request_checks", { number: 12 });
  expect(checks).toContain("tool error=false");

  // A pull request that does not exist is the forge's own refusal, not an invented answer.
  const missing = await call(thread.id, "orbyn_pull_request_read", { number: 999 });
  expect(missing).toContain("tool error=true");

  // A write tool in a supervised thread waits for an approval; nothing reaches the forge, and cancelling ends it.
  const callsBefore = service.ghCalls().length;
  await service.api("POST", `/api/threads/${thread.id}/runs`, { prompt: `[mcp-call:orbyn_pull_request_respond]${JSON.stringify({ number: 12, thread: "T1", body: "Thanks", resolved: true })}[/mcp-call]` });
  await expect.poll(async () => (await service.api<{ active_run: { id: string; state: string } | null }>("GET", `/api/threads/${thread.id}`)).active_run?.state, { timeout: 30_000 }).toBe("awaiting_approval");
  expect(service.ghCalls().slice(callsBefore).some((c) => c.join(" ").includes("addPullRequestReviewThread"))).toBe(false);
  const held = (await service.api<{ active_run: { id: string } }>("GET", `/api/threads/${thread.id}`)).active_run.id;
  await service.api("POST", `/api/runs/${held}/cancel`, {});
  await settled(service, thread.id);
  expect(service.ghCalls().slice(callsBefore).length).toBe(0);

  // Once the thread may act, the reply and the resolution are two GraphQL calls and one audit row.
  await service.api("PATCH", `/api/threads/${thread.id}`, { permission_mode: "full_access" });
  const responded = await call(thread.id, "orbyn_pull_request_respond", { number: 12, thread: "T1", body: "Thanks", resolved: true });
  expect(responded).toContain("tool error=false");
  expect(responded).toContain("\"replied\":true");
  expect(responded).toContain("\"resolved\":true");
  const log = service.ghCalls().map((c) => c.join(" ")).join("\n");
  expect(log).toContain("addPullRequestReviewThreadReply");
  expect(log).toContain("resolveReviewThread");
  const audit = await service.api<{ action: string; target?: string }[]>("GET", "/api/audit?limit=100");
  expect(audit.some((row) => row.action === "git.pull_thread_respond" && row.target === "T1")).toBe(true);
});
