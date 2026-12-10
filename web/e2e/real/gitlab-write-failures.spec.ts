import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startGitLabStandIn, type GitLabStandIn, type RecordedGitLabRequest } from "./gitlab-standin";

/**
 * R15, GitLab writes that fail or are rate limited, through a real `orbynd` with `ORBYN_ISSUES=1` against the stand-in GitLab
 * (`gitlab-standin.ts`, `failWrites`) that the debug-only `ORBYN_E2E_TRACKER_ORIGIN_GITLAB` override points the service at.
 * Same setup as `gitlab-issue-writes.spec.ts`. Every claim is read from the service's own HTTP routes
 * (`POST /api/issues/item/create|comment|react`, no browser) and from what the stand-in recorded and stores.
 *
 * Expected, from `gitlab.rs` (`failure`, `send`) and `issues/mod.rs` (`possibly_created`):
 * - a `500` is `TrackerUnavailable`, HTTP 502; a create words it as "possibly created", a comment or reaction as "GitLab did not answer.";
 * - a `429` is `TrackerRateLimited`, HTTP 429, "GitLab asked us to slow down. Try again in N seconds." (`Retry-After`) or "in a minute";
 * - the tracker's own message is never passed on, the write is sent once (no retry), and the token is in no answer or request.
 *
 * Not covered: the service's own log (`service.ts` exposes none), the issue page's UI, a timeout or a dropped connection.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(90_000);

const HOST = "https://gitlab.example.test";
const SCOPE = "acme/widgets";
const UPSTREAM_500 = "stand-in upstream detail";
const UPSTREAM_429 = "stand-in rate limit";

let gitlab: GitLabStandIn;
let service: Service;

test.beforeAll(async () => {
  gitlab = await startGitLabStandIn({ scope: SCOPE });
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
  await service.api("POST", "/api/issues/trackers/gitlab/connect", { host: HOST, token: gitlab.token });
});
test.beforeEach(() => gitlab.failWrites(null));
test.afterEach(() => gitlab.failWrites(null));
test.afterAll(async () => {
  await service?.stop();
  await gitlab?.stop();
});

const line = (request: RecordedGitLabRequest) => `${request.method} ${request.path.replace(gitlab.prefix, "")}`;
const writes = (from: number) => gitlab.requests.slice(from).filter((request) => request.method !== "GET");
const errors: string[] = [];

/** The service's answer to a failing call, as `service.api` words it: `METHOD path: status body`. */
const failure = async (path: string, body: Record<string, unknown>) => {
  try {
    await service.api("POST", path, { tracker: "gitlab", scope: SCOPE, ...body });
    return "";
  } catch (error) {
    const message = (error as Error).message;
    errors.push(message);
    return message;
  }
};
const refused = (message: string) => {
  expect(message).not.toContain(gitlab.token);
  expect(message).not.toContain(UPSTREAM_500);
  expect(message).not.toContain(UPSTREAM_429);
};

const POSSIBLY = "GitLab did not answer, so the issue was possibly created. Re-read the list before writing it again.";
const DID_NOT_ANSWER = "GitLab did not answer.";

const qs = `tracker=gitlab&scope=${encodeURIComponent(SCOPE)}`;
const read = (key: string) => service.api<{ comments: { body: string }[]; reactions: { content: string; count: number }[] | null }>("GET", `/api/issues/item?${qs}&key=${key}`);
const react = (on: boolean) => failure("/api/issues/item/react", { key: "1", reaction: "thumbs_up", on });

test("create answers 500 as a possibly-created 502, sends one POST and stores nothing", async () => {
  gitlab.failWrites(500);
  const from = gitlab.requests.length;
  const message = await failure("/api/issues/item/create", { title: "Will not land", body: "Body." });
  expect(message).toContain("502");
  expect(message).toContain(POSSIBLY);
  refused(message);
  expect(gitlab.requests.slice(from).map(line)).toEqual(["POST /issues"]);
  expect(gitlab.issue(3)).toBeUndefined();
});

test("create answers 429 with the rate-limit sentence, one POST, and a missing Retry-After is a minute", async () => {
  gitlab.failWrites(429, { retryAfter: "30" });
  let from = gitlab.requests.length;
  const message = await failure("/api/issues/item/create", { title: "Too fast" });
  expect(message).toContain("429");
  expect(message).toContain("GitLab asked us to slow down. Try again in 30 seconds.");
  expect(message).not.toContain("possibly created");
  refused(message);
  expect(gitlab.requests.slice(from).map(line)).toEqual(["POST /issues"]);

  gitlab.failWrites(429);
  from = gitlab.requests.length;
  const bare = await failure("/api/issues/item/create", { title: "Too fast" });
  expect(bare).toContain("429");
  expect(bare).toContain("GitLab asked us to slow down. Try again in a minute.");
  refused(bare);
  expect(gitlab.requests.slice(from).map(line)).toEqual(["POST /issues"]);
  expect(gitlab.issue(3)).toBeUndefined();
});

for (const status of [500, 429] as const) {
  test(`comment answers ${status}: the sentence, one POST, and the comment list is unchanged`, async () => {
    const before = (await read("1")).comments.map((entry) => entry.body);
    const stored = gitlab.issue(1)?.notes?.length;
    gitlab.failWrites(status, status === 429 ? { retryAfter: "45" } : undefined);
    const from = gitlab.requests.length;
    const message = await failure("/api/issues/item/comment", { key: "1", body: "Never lands." });
    expect(message).toContain(status === 500 ? "502" : "429");
    expect(message).toContain(status === 500 ? DID_NOT_ANSWER : "GitLab asked us to slow down. Try again in 45 seconds.");
    expect(message).not.toContain("possibly created");
    refused(message);
    expect(gitlab.requests.slice(from).map(line)).toEqual(["POST /issues/1/notes"]);
    expect(gitlab.issue(1)?.notes).toHaveLength(stored ?? -1);
    gitlab.failWrites(null);
    expect((await read("1")).comments.map((entry) => entry.body)).toEqual(before);
  });
}

for (const status of [500, 429] as const) {
  test(`react answers ${status}: the sentence, the write is sent once and no award is stored`, async () => {
    gitlab.failWrites(status, status === 429 ? { retryAfter: "10" } : undefined);
    const from = gitlab.requests.length;
    const message = await react(true);
    expect(message).toContain(status === 500 ? "502" : "429");
    expect(message).toContain(status === 500 ? DID_NOT_ANSWER : "GitLab asked us to slow down. Try again in 10 seconds.");
    refused(message);
    expect(writes(from).map(line)).toEqual(["POST /issues/1/award_emoji"]);
    expect(gitlab.awards(1)).toEqual([]);
  });
}

test("a failing removal is one DELETE and leaves the award in place", async () => {
  await service.api("POST", "/api/issues/item/react", { tracker: "gitlab", scope: SCOPE, key: "1", reaction: "thumbs_up", on: true });
  expect(gitlab.awards(1).map((award) => award.user)).toEqual(["ada"]);
  gitlab.failWrites(500);
  const from = gitlab.requests.length;
  const message = await react(false);
  expect(message).toContain("502");
  expect(message).toContain(DID_NOT_ANSWER);
  refused(message);
  const sent = writes(from);
  expect(sent).toHaveLength(1);
  expect(sent[0]?.method).toBe("DELETE");
  expect(gitlab.awards(1).map((award) => award.user)).toEqual(["ada"]);
  gitlab.failWrites(null);
  await service.api("POST", "/api/issues/item/react", { tracker: "gitlab", scope: SCOPE, key: "1", reaction: "thumbs_up", on: false });
  expect(gitlab.awards(1)).toEqual([]);
});

test("once the failure is switched off the same calls work, each writing once", async () => {
  gitlab.failWrites(500);
  await failure("/api/issues/item/create", { title: "Second try" });
  await failure("/api/issues/item/comment", { key: "1", body: "Second try." });
  gitlab.failWrites(null);

  let from = gitlab.requests.length;
  const detail = await service.api<{ key: string; title: string }>("POST", "/api/issues/item/create", { tracker: "gitlab", scope: SCOPE, title: "Second try" });
  expect(detail).toMatchObject({ key: "3", title: "Second try" });
  expect(writes(from).map(line)).toEqual(["POST /issues"]);

  from = gitlab.requests.length;
  const note = await service.api<{ body: string }>("POST", "/api/issues/item/comment", { tracker: "gitlab", scope: SCOPE, key: "1", body: "Second try." });
  expect(note.body).toBe("Second try.");
  expect(writes(from).map(line)).toEqual(["POST /issues/1/notes"]);

  from = gitlab.requests.length;
  await service.api("POST", "/api/issues/item/react", { tracker: "gitlab", scope: SCOPE, key: "1", reaction: "thumbs_up", on: true });
  expect(writes(from).map(line)).toEqual(["POST /issues/1/award_emoji"]);
  await service.api("POST", "/api/issues/item/react", { tracker: "gitlab", scope: SCOPE, key: "1", reaction: "thumbs_up", on: false });
  expect(gitlab.awards(1)).toEqual([]);
});

test("the token is in no error the service returned and in nothing the stand-in recorded", async () => {
  gitlab.failWrites(500);
  await failure("/api/issues/item/create", { title: "Leak check" });
  gitlab.failWrites(429, { retryAfter: "5" });
  await failure("/api/issues/item/comment", { key: "1", body: "Leak check." });
  expect(errors.length).toBeGreaterThan(0);
  for (const message of errors) refused(message);
  expect(JSON.stringify(gitlab.requests)).not.toContain(gitlab.token);
  expect(gitlab.requests.every((request) => request.authorized)).toBe(true);
  // The service exposes no log of its own to search (`service.ts`), so that check is not made here.
});
