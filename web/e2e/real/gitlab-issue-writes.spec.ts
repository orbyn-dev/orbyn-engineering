import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startGitLabStandIn, type GitLabStandIn, type RecordedGitLabRequest } from "./gitlab-standin";

/**
 * R15, GitLab create, comment and react through a real `orbynd` with `ORBYN_ISSUES=1`, against a stand-in GitLab
 * (`gitlab-standin.ts`) that the debug-only `ORBYN_E2E_TRACKER_ORIGIN_GITLAB` override points the service at, with tokens kept in
 * memory (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The GitLab is connected through the real connect route with the
 * stand-in's own token; the scope comes from the project's git remote. Every claim is read from the service's own HTTP routes
 * (`POST /api/issues/item/create|comment|react`, no browser) and from what the stand-in recorded and stores. No real GitLab is
 * contacted (loopback only, the token never printed), so its field names and write answers stay UNVERIFIED (docs/issues.md,
 * "GitLab as built").
 *
 * Real: the service, its checks before a send, the GitLab client's requests. Stand-in: GitLab's create, note and award answers,
 * the signed-in user lookup and storage of what was written.
 * Covered: create (title, description, label, numeric assignee), its refusals before any send, comment and its refusals, react
 * add and remove on the issue and on a note, both idempotent (a repeat writes nothing, another person's award is never taken).
 * Not covered: the issue page's own forms (this drives the routes), templates, a failing or slow GitLab, an award list past
 * 500 rows, and a real keychain.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(90_000);

const HOST = "https://gitlab.example.test";
const SCOPE = "acme/widgets";
const KIB64 = 64 * 1024;
const footer = "\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";

let gitlab: GitLabStandIn;
let service: Service;

test.beforeAll(async () => {
  // Grace already holds a thumbsup on issue 1 and a heart on its note 101: they are not the signed-in user's (ada).
  gitlab = await startGitLabStandIn({
    scope: SCOPE,
    awards: [
      { iid: 1, name: "thumbsup", user: "grace" },
      { iid: 1, note: 101, name: "heart", user: "grace" },
    ],
  });
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
});
test.afterAll(async () => {
  await service?.stop();
  await gitlab?.stop();
});

const since = (from: number): RecordedGitLabRequest[] => gitlab.requests.slice(from);
const line = (request: RecordedGitLabRequest) => `${request.method} ${request.path.replace(gitlab.prefix, "")}`;
const writes = (from: number) => since(from).filter((request) => request.method !== "GET");
const failure = async (path: string, body: Record<string, unknown>) => {
  try {
    await service.api("POST", path, { tracker: "gitlab", scope: SCOPE, ...body });
    return "";
  } catch (error) {
    return (error as Error).message;
  }
};

interface Detail {
  key: string;
  title: string;
  body: string;
  labels: { name: string }[];
  assignees: { login: string }[];
  states: { name: string }[] | null;
  comments: { id: string; body: string }[];
  reactions: { content: string; count: number }[] | null;
}

const qs = `tracker=gitlab&scope=${encodeURIComponent(SCOPE)}`;
const read = (key: string) => service.api<Detail>("GET", `/api/issues/item?${qs}&key=${key}`);
const create = (fields: Record<string, unknown>) => service.api<Detail>("POST", "/api/issues/item/create", { tracker: "gitlab", scope: SCOPE, ...fields });
const comment = (key: string, body: string) =>
  service.api<{ id: string; author: { login: string } | null; body: string }>("POST", "/api/issues/item/comment", { tracker: "gitlab", scope: SCOPE, key, body });
const react = (on: boolean, comment_id?: string) =>
  service.api<Detail>("POST", "/api/issues/item/react", { tracker: "gitlab", scope: SCOPE, key: "1", reaction: "thumbs_up", on, ...(comment_id ? { comment_id } : {}) });

test("connect GitLab with the stand-in's token", async () => {
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/gitlab/connect", { host: HOST, token: gitlab.token });
  expect(row).toMatchObject({ tracker: "gitlab", connected: true });
  expect(JSON.stringify(row)).not.toContain(gitlab.token);
});

test("create sends one POST: labels comma-joined, assignee ids numeric, and answers the new issue without a second read", async () => {
  const from = gitlab.requests.length;
  const detail = await create({ title: "Crash on save", body: "Steps to reproduce.", labels: ["bug"], assignees: ["13"] });
  const postedBody = "Steps to reproduce." + footer;
  expect(detail).toMatchObject({ key: "3", title: "Crash on save", body: postedBody, comments: [] });
  expect(detail.labels).toEqual([{ name: "bug" }]);
  expect(detail.assignees).toEqual([{ login: "linus" }]);
  expect(detail.states?.map((state) => state.name)).toEqual(["Open", "Closed"]);

  const made = since(from);
  expect(made.map(line)).toEqual(["POST /issues"]);
  expect(made[0]?.body).toEqual({ title: "Crash on save", description: postedBody, labels: "bug", assignee_ids: [13] });
  expect(made[0]?.authorized).toBe(true);
  expect(gitlab.issue(3)).toMatchObject({ title: "Crash on save", description: postedBody, labels: ["bug"], assignees: [13], state: "opened" });

  const shown = await read("3");
  expect(shown).toMatchObject({ key: "3", title: "Crash on save", body: postedBody });
  expect(shown.labels).toEqual([{ name: "bug" }]);
  expect(shown.assignees).toEqual([{ login: "linus" }]);
});

test("a blank title, a comma in a label, a non-numeric assignee or a body over 64 KiB is refused and nothing is sent", async () => {
  const from = gitlab.requests.length;
  const blank = await failure("/api/issues/item/create", { title: "   " });
  expect(blank).toContain("400");
  expect(blank).toContain("The issue needs a title.");
  // The service allows a comma in a label; the GitLab client refuses it before a send, as GitLab would split it in two.
  const comma = await failure("/api/issues/item/create", { title: "T", labels: ["a,b"] });
  expect(comma).toContain("400");
  expect(comma).toContain("A GitLab label cannot contain a comma.");
  const login = await failure("/api/issues/item/create", { title: "T", assignees: ["ada"] });
  expect(login).toContain("400");
  expect(login).toContain("A GitLab assignee is a numeric candidate id.");
  const long = await failure("/api/issues/item/create", { title: "T", body: "x".repeat(KIB64 + 1) });
  expect(long).toContain("400");
  expect(long).toContain("The issue body is over 64 KiB.");
  expect(since(from)).toHaveLength(0);
  expect(gitlab.issue(4)).toBeUndefined();
});

test("a body of exactly 64 KiB including the attribution is sent whole", async () => {
  const from = gitlab.requests.length;
  const body = "y".repeat(KIB64 - new TextEncoder().encode(footer).length);
  const detail = await create({ title: "At the limit", body });
  expect(detail.key).toBe("4");
  expect(since(from).map(line)).toEqual(["POST /issues"]);
  expect(gitlab.issue(4)?.description).toBe(body + footer);
  expect(gitlab.issue(4)?.description).toHaveLength(KIB64);
  expect(new TextEncoder().encode(detail.body).length).toBeLessThanOrEqual(KIB64);
});

test("comment sends one POST, answers the note by its author, and the issue then lists it", async () => {
  const from = gitlab.requests.length;
  const written = await comment("1", "Looks good to me.");
  expect(written).toMatchObject({ id: "103", author: { login: "ada" }, body: "Looks good to me." });
  const made = since(from);
  expect(made.map(line)).toEqual(["POST /issues/1/notes"]);
  expect(made[0]?.body).toEqual({ body: "Looks good to me." });
  expect(gitlab.issue(1)?.notes?.at(-1)).toMatchObject({ id: 103, body: "Looks good to me.", user: "ada" });
  // The system note is no comment; the new one follows the existing one.
  expect((await read("1")).comments.map((entry) => entry.body)).toEqual(["Seen on staging.", "Looks good to me."]);
});

test("a blank comment, or one over 64 KiB, is refused and nothing is sent", async () => {
  const from = gitlab.requests.length;
  for (const body of ["", "  \n\t "]) {
    const message = await failure("/api/issues/item/comment", { key: "1", body });
    expect(message).toContain("400");
    expect(message).toContain("The comment is empty.");
  }
  const long = await failure("/api/issues/item/comment", { key: "1", body: "z".repeat(KIB64 + 1) });
  expect(long).toContain("400");
  expect(long).toContain("The comment is over 64 KiB.");
  expect(since(from)).toHaveLength(0);
});

test("react on the issue: add is one POST, a repeat writes nothing, remove is one DELETE, a repeat writes nothing", async () => {
  let from = gitlab.requests.length;
  const added = await react(true);
  // The signed-in user is looked up, then the award list is read for their own award, then the one write, then the issue read back.
  expect(since(from).map((request) => `${request.method} ${request.path.replace(gitlab.prefix, "")}`)).toEqual([
    "GET /api/v4/user",
    "GET /issues/1/award_emoji",
    "POST /issues/1/award_emoji",
    "GET /issues/1",
    "GET /issues/1/notes",
    "GET /issues/1/resource_state_events",
    "GET /issues/1/award_emoji",
  ]);
  expect(writes(from).map((request) => request.query)).toEqual([{ name: "thumbsup" }]);
  // Grace's own thumbsup was there already: two now, and it was not mistaken for the signed-in user's.
  expect(added.reactions).toEqual([{ content: "thumbsup", count: 2 }]);
  expect(gitlab.awards(1).map((award) => `${award.user}:${award.name}`)).toEqual(["grace:thumbsup", "ada:thumbsup"]);

  from = gitlab.requests.length;
  expect((await react(true)).reactions).toEqual([{ content: "thumbsup", count: 2 }]);
  expect(writes(from)).toEqual([]);

  from = gitlab.requests.length;
  const removed = await react(false);
  const deletes = writes(from);
  expect(deletes).toHaveLength(1);
  expect(deletes[0]?.method).toBe("DELETE");
  expect(deletes[0]?.path.replace(gitlab.prefix, "")).toMatch(/^\/issues\/1\/award_emoji\/\d+$/);
  expect(removed.reactions).toEqual([{ content: "thumbsup", count: 1 }]);
  expect(gitlab.awards(1).map((award) => award.user)).toEqual(["grace"]);

  from = gitlab.requests.length;
  expect((await react(false)).reactions).toEqual([{ content: "thumbsup", count: 1 }]);
  expect(writes(from)).toEqual([]);
  expect(gitlab.awards(1)).toHaveLength(1);
});

test("react on a note: the same four steps against the note's own award path, leaving the issue's counts alone", async () => {
  const noteAwards = "/issues/1/notes/101/award_emoji";
  let from = gitlab.requests.length;
  const added = await react(true, "101");
  expect(writes(from).map((request) => [line(request), request.query])).toEqual([[`POST ${noteAwards}`, { name: "thumbsup" }]]);
  expect(gitlab.awards(1, 101).map((award) => `${award.user}:${award.name}`)).toEqual(["grace:heart", "ada:thumbsup"]);
  // The answer's counts are the issue's, not the note's.
  expect(added.reactions).toEqual([{ content: "thumbsup", count: 1 }]);

  from = gitlab.requests.length;
  await react(true, "101");
  expect(writes(from)).toEqual([]);

  from = gitlab.requests.length;
  await react(false, "101");
  const deletes = writes(from);
  expect(deletes.map((request) => request.method)).toEqual(["DELETE"]);
  expect(deletes[0]?.path.replace(gitlab.prefix, "")).toMatch(/^\/issues\/1\/notes\/101\/award_emoji\/\d+$/);
  expect(gitlab.awards(1, 101).map((award) => award.user)).toEqual(["grace"]);

  from = gitlab.requests.length;
  await react(false, "101");
  expect(writes(from)).toEqual([]);
  expect(gitlab.awards(1, 101)).toHaveLength(1);
});

test("the stand-in answered every request it was sent, and the token is in none of them", async () => {
  expect(gitlab.requests.every((request) => request.authorized)).toBe(true);
  expect(gitlab.requests.filter((request) => request.status === 404)).toEqual([]);
  expect(JSON.stringify(gitlab.requests)).not.toContain(gitlab.token);
});
