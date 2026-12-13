import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startForgejoStandIn, type ForgejoStandIn, type RecordedForgejoRequest } from "./forgejo-standin";

/**
 * R15, Forgejo issue create, comment and react through a real `orbynd` with `ORBYN_ISSUES=1`, against a stand-in Forgejo
 * (`forgejo-standin.ts`) that the debug-only `ORBYN_E2E_TRACKER_ORIGIN_FORGEJO` override points the service at, with tokens kept in
 * memory (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The Forgejo is connected through the real connect route with the stand-in's own
 * token; the scope comes from the project's git remote. Every claim is read from the service's own routes (`service.api`, no browser) and
 * from what the stand-in recorded and stores. Real: the service, its routes, validation and Forgejo client. Stand-in: Forgejo, so its field
 * names and write answers stay UNVERIFIED against a real Forgejo or Codeberg (docs/issues.md, "Forgejo as built"). Loopback only; the token
 * is sent as a header, never printed or asserted into output.
 *
 * Covered: create (labels sent as ids, assignees as logins, read back), its refusals before send (blank title, unknown label), comment
 * (and a blank one), reaction add and remove on the issue and on a comment, each repeated (idempotent, nothing written), and an unknown
 * reaction word. Not covered: templates, the issue page's own controls, the other trackers and a real keychain.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(90_000);

const HOST = "https://forge.example.test";
const SCOPE = "acme/widgets";

let forgejo: ForgejoStandIn;
let service: Service;

test.beforeAll(async () => {
  forgejo = await startForgejoStandIn({ scope: SCOPE });
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: forgejo.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
});
test.afterAll(async () => {
  await service?.stop();
  await forgejo?.stop();
});

const since = (from: number): RecordedForgejoRequest[] => forgejo.requests.slice(from);
const line = (request: RecordedForgejoRequest) => `${request.method} ${request.path.replace(`/api/v1/repos/${SCOPE}`, "")}`;
const writes = (from: number) => since(from).filter((request) => request.method !== "GET");
const failure = async (method: string, path: string, body?: unknown) => {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
};

interface Detail {
  key: string;
  title: string;
  body: string;
  author: { login: string } | null;
  labels: { name: string }[];
  assignees: { login: string }[];
  comments: { id: string; body: string; author: { login: string } | null }[];
  reactions: { content: string; count: number }[] | null;
}

const qs = `tracker=forgejo&scope=${encodeURIComponent(SCOPE)}`;
const base = { tracker: "forgejo", scope: SCOPE };

test("connect stores the host with the real token", async () => {
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: forgejo.token });
  expect(row).toMatchObject({ tracker: "forgejo", connected: true, host: HOST });
  expect(forgejo.requests).toHaveLength(0);
});

test("create sends one POST with label ids and assignee logins, answers the new issue, and a read returns it", async () => {
  const from = forgejo.requests.length;
  const created = await service.api<Detail>("POST", "/api/issues/item/create", { ...base, title: "  Crash on resume  ", body: "Steps: resume twice.", labels: ["docs"], assignees: ["ada"] });
  const postedBody = "Steps: resume twice.\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";
  expect(created).toMatchObject({ key: "3", title: "Crash on resume", body: postedBody });
  expect(created.labels).toEqual([{ name: "docs" }]);
  expect(created.assignees).toEqual([{ login: "ada" }]);
  expect(created.comments).toEqual([]);

  // Label names are looked up first (Forgejo writes labels by id), then one POST; the title arrives trimmed.
  expect(since(from).map(line)).toEqual(["GET /labels", "POST /issues"]);
  expect(writes(from)[0]?.body).toEqual({ title: "Crash on resume", body: postedBody, labels: [2], assignees: ["ada"] });
  expect(since(from).every((request) => request.authorized)).toBe(true);
  expect(forgejo.issue(3)).toMatchObject({ title: "Crash on resume", state: "open", assignees: ["ada"] });

  const read = await service.api<Detail>("GET", `/api/issues/item?${qs}&key=3`);
  expect(read).toMatchObject({ key: "3", title: "Crash on resume", body: postedBody });
  expect(read.labels).toEqual([{ name: "docs" }]);
});

test("a blank title or an unknown label is refused before any write", async () => {
  let from = forgejo.requests.length;
  const blank = await failure("POST", "/api/issues/item/create", { ...base, title: "   " });
  expect(blank).toContain("400");
  expect(blank).toContain("The issue needs a title.");
  expect(since(from)).toHaveLength(0);

  // The label lookup is the only thing sent: it is a read, and the refusal comes before the POST.
  from = forgejo.requests.length;
  const unknown = await failure("POST", "/api/issues/item/create", { ...base, title: "Never made", labels: ["no-such-label"] });
  expect(unknown).toContain("400");
  expect(unknown).toContain("Forgejo has no label by one of the names given.");
  expect(writes(from)).toEqual([]);
  expect(forgejo.issue(4)).toBeUndefined();
});

test("comment sends one POST and answers its author and body, and the issue read lists it", async () => {
  const from = forgejo.requests.length;
  const comment = await service.api<{ id: string; body: string; author: { login: string } | null }>("POST", "/api/issues/item/comment", { ...base, key: "1", body: "Reproduced on main." });
  expect(comment).toMatchObject({ body: "Reproduced on main.", author: { login: "grace" } });
  expect(since(from).map(line)).toEqual(["POST /issues/1/comments"]);
  expect(writes(from)[0]?.body).toEqual({ body: "Reproduced on main." });
  expect(forgejo.comments(1).map((row) => row.body)).toEqual(["Seen on staging.", "Reproduced on main."]);

  const read = await service.api<Detail>("GET", `/api/issues/item?${qs}&key=1`);
  expect(read.comments.map((row) => row.body)).toEqual(["Seen on staging.", "Reproduced on main."]);
  expect(read.comments.at(-1)?.id).toBe(comment.id);
});

test("a blank comment is refused and nothing is sent", async () => {
  const from = forgejo.requests.length;
  const before = forgejo.comments(1).length;
  const message = await failure("POST", "/api/issues/item/comment", { ...base, key: "1", body: "  \n " });
  expect(message).toContain("400");
  expect(message).toContain("The comment is empty.");
  expect(since(from)).toHaveLength(0);
  expect(forgejo.comments(1)).toHaveLength(before);
});

test("a reaction on the issue: add writes once, a second add writes nothing, remove sends one DELETE, a second remove writes nothing", async () => {
  const react = (on: boolean) => service.api<Detail>("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "thumbs_up", on });
  let from = forgejo.requests.length;
  const added = await react(true);
  expect(added.reactions).toEqual([{ content: "+1", count: 1 }]);
  // The signed-in login and the reaction rows are read first; the write follows; then the issue and its counts are read back.
  expect(since(from).map(line)).toEqual([
    "GET /api/v1/user",
    "GET /issues/1/reactions",
    "POST /issues/1/reactions",
    "GET /issues/1",
    "GET /issues/1/comments",
    "GET /issues/1/timeline",
    "GET /issues/1/reactions",
  ]);
  expect(writes(from).map((request) => request.body)).toEqual([{ content: "+1" }]);
  expect(forgejo.reactions("issue", 1)).toEqual([{ login: "grace", content: "+1" }]);

  from = forgejo.requests.length;
  const again = await react(true);
  expect(again.reactions).toEqual([{ content: "+1", count: 1 }]);
  expect(writes(from)).toEqual([]);

  from = forgejo.requests.length;
  const removed = await react(false);
  expect(removed.reactions ?? []).toEqual([]);
  expect(writes(from).map((request) => [request.method, request.body, request.status])).toEqual([["DELETE", { content: "+1" }, 204]]);
  expect(forgejo.reactions("issue", 1)).toEqual([]);

  from = forgejo.requests.length;
  await react(false);
  expect(writes(from)).toEqual([]);
});

test("a reaction on a comment goes to the comment's own path, with the same add and remove rules", async () => {
  const commentId = forgejo.comments(1)[0]?.id;
  expect(commentId).toBeDefined();
  const react = (on: boolean) => service.api<Detail>("POST", "/api/issues/item/react", { ...base, key: "1", comment_id: String(commentId), reaction: "heart", on });
  const path = `POST /issues/comments/${commentId}/reactions`;

  let from = forgejo.requests.length;
  await react(true);
  expect(writes(from).map((request) => [line(request), request.body])).toEqual([[path, { content: "heart" }]]);
  expect(forgejo.reactions("comment", commentId ?? 0)).toEqual([{ login: "grace", content: "heart" }]);
  expect(forgejo.reactions("issue", 1)).toEqual([]);

  from = forgejo.requests.length;
  await react(true);
  expect(writes(from)).toEqual([]);

  from = forgejo.requests.length;
  await react(false);
  expect(writes(from).map((request) => [line(request), request.body])).toEqual([[`DELETE /issues/comments/${commentId}/reactions`, { content: "heart" }]]);
  expect(forgejo.reactions("comment", commentId ?? 0)).toEqual([]);

  from = forgejo.requests.length;
  await react(false);
  expect(writes(from)).toEqual([]);
});

test("a reaction the contract lacks is refused when the body is read, and nothing is sent", async () => {
  // Observed status is whatever the router answers for a body that fails to parse; only that it is a 4xx and sends nothing is asserted.
  const from = forgejo.requests.length;
  const message = await failure("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "facepalm", on: true });
  expect(message).toMatch(/: 4\d\d /);
  expect(since(from)).toHaveLength(0);
});

test("the stand-in answered every request it was sent, and the token is in none of them", async () => {
  expect(forgejo.requests.every((request) => request.authorized)).toBe(true);
  expect(forgejo.requests.filter((request) => request.status === 404)).toEqual([]);
  expect(JSON.stringify(forgejo.requests)).not.toContain(forgejo.token);
});
