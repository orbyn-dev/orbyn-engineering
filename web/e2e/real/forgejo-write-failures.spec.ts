import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startForgejoStandIn, type ForgejoStandIn, type RecordedForgejoRequest } from "./forgejo-standin";

/**
 * R15, Forgejo writes that fail or are rate limited, through a real `orbynd` with `ORBYN_ISSUES=1`, against the stand-in Forgejo
 * (`forgejo-standin.ts`, `failWrites`). Every claim is read from the service's own routes (`service.api`, no browser) and from what the
 * stand-in recorded and stores. Real: the service, its routes and Forgejo client. Stand-in: Forgejo, so a real Forgejo's failure bodies and
 * `Retry-After` handling stay UNVERIFIED. Loopback only.
 *
 * The sentences asserted are the ones the code gives (`issues/forgejo.rs` `failure`, `issues/mod.rs` `possibly_created`): a `500` is
 * "Forgejo did not answer." (on a create, with the "possibly created" tail), a `429` is "Forgejo asked us to slow down. Try again ...",
 * and the tracker's own message never reaches the person. Each failing write is sent at most once, changes nothing, and the same call
 * works once the failure is off. The service's own log output is not captured by `startProject` (stderr is inherited), so nothing is
 * asserted about it; the token is checked in the error bodies and in what the stand-in recorded.
 *
 * Not covered: update and state writes, the other trackers, a real keychain.
 */

test.describe.configure({ mode: "parallel" });
test.setTimeout(90_000);

const HOST = "https://forge.example.test";
const SCOPE = "acme/widgets";
const base = { tracker: "forgejo", scope: SCOPE };

const DID_NOT_ANSWER = "Forgejo did not answer.";
const POSSIBLY_CREATED = "Forgejo did not answer, so the issue was possibly created. Re-read the list before writing it again.";
const SLOW_DOWN_DEFAULT = "Forgejo asked us to slow down. Try again in a minute.";
const SLOW_DOWN_30 = "Forgejo asked us to slow down. Try again in 30 seconds.";
// What the stand-in says upstream; the service must never pass it on.
const UPSTREAM_DETAIL = /stand-in Forgejo upstream|swagger/;

let forgejo: ForgejoStandIn;
let service: Service;
const errorBodies: string[] = [];

test.beforeEach(async () => {
  forgejo = await startForgejoStandIn({ scope: SCOPE });
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: forgejo.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: forgejo.token });
  expect(row).toMatchObject({ tracker: "forgejo", connected: true });
  errorBodies.length = 0;
});
test.afterEach(async () => {
  // The token is in no body the service returned and in nothing the stand-in recorded (paths, queries, bodies).
  for (const body of errorBodies) expect(body).not.toContain(forgejo.token);
  expect(JSON.stringify(forgejo.requests)).not.toContain(forgejo.token);
  await service?.stop();
  await forgejo?.stop();
});

const since = (from: number): RecordedForgejoRequest[] => forgejo.requests.slice(from);
const line = (request: RecordedForgejoRequest) => `${request.method} ${request.path.replace(`/api/v1/repos/${SCOPE}`, "")}`;
const writes = (from: number) => since(from).filter((request) => request.method !== "GET");

interface Failure {
  status: number;
  code: string;
  message: string;
}

/** Calls a route that must fail and returns the status, the error code and the person-facing message of its JSON answer. */
async function failed(method: string, path: string, body?: unknown): Promise<Failure> {
  let text = "";
  try {
    await service.api(method, path, body);
  } catch (error) {
    text = (error as Error).message;
  }
  expect(text, `${method} ${path} should have failed`).not.toBe("");
  errorBodies.push(text);
  const match = /^[A-Z]+ \S+: (\d{3}) ([\s\S]*)$/.exec(text);
  const parsed = JSON.parse(match?.[2] ?? "{}") as { code?: string; message?: string };
  return { status: Number(match?.[1] ?? 0), code: parsed.code ?? "", message: parsed.message ?? "" };
}

interface Detail {
  key: string;
  title: string;
  reactions: { content: string; count: number }[] | null;
}

const create = (title: string) => service.api<Detail>("POST", "/api/issues/item/create", { ...base, title });
const comment = (body: string) => service.api<{ body: string }>("POST", "/api/issues/item/comment", { ...base, key: "1", body });
const react = (on: boolean, extra: Record<string, unknown> = {}) => service.api<Detail>("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "heart", on, ...extra });
const post = (method: string, path: string) => (request: RecordedForgejoRequest) => request.method === method && request.path.endsWith(path);

test.describe("create", () => {
  test("a 500 answers the possibly-created sentence, sends one POST, and stores nothing", async () => {
    forgejo.failWrites(500);
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/create", { ...base, title: "Crash on resume" });
    expect(result).toEqual({ status: 502, code: "tracker_unavailable", message: POSSIBLY_CREATED });
    expect(result.message).not.toMatch(UPSTREAM_DETAIL);
    expect(since(from).filter(post("POST", "/issues"))).toHaveLength(1);
    expect(writes(from)).toHaveLength(1);
    expect(forgejo.issue(3)).toBeUndefined();
  });

  test("a 429 answers the rate-limit sentence, not the possibly-created one, and sends one POST", async () => {
    forgejo.failWrites(429);
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/create", { ...base, title: "Crash on resume" });
    expect(result).toEqual({ status: 429, code: "rate_limited", message: SLOW_DOWN_DEFAULT });
    expect(result.message).not.toMatch(UPSTREAM_DETAIL);
    expect(writes(from)).toHaveLength(1);
    expect(forgejo.issue(3)).toBeUndefined();
  });

  test("a 429 with Retry-After says the wait in seconds", async () => {
    forgejo.failWrites(429, { retryAfter: "30" });
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/create", { ...base, title: "Crash on resume" });
    expect(result).toEqual({ status: 429, code: "rate_limited", message: SLOW_DOWN_30 });
    expect(writes(from)).toHaveLength(1);
  });

  test("after the failure is switched off the same create works, once", async () => {
    forgejo.failWrites(500);
    await failed("POST", "/api/issues/item/create", { ...base, title: "Crash on resume" });
    forgejo.failWrites(null);
    const from = forgejo.requests.length;
    const created = await create("Crash on resume");
    expect(created).toMatchObject({ key: "3", title: "Crash on resume" });
    expect(writes(from)).toHaveLength(1);
    expect(forgejo.issue(3)).toMatchObject({ title: "Crash on resume" });
    const read = await service.api<{ title: string }>("GET", `/api/issues/item?tracker=forgejo&scope=${encodeURIComponent(SCOPE)}&key=3`);
    expect(read.title).toBe("Crash on resume");
  });
});

test.describe("comment", () => {
  test("a 500 answers 'did not answer', sends one POST, and the comment list is unchanged", async () => {
    const before = forgejo.comments(1);
    forgejo.failWrites(500);
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/comment", { ...base, key: "1", body: "Reproduced on main." });
    expect(result).toEqual({ status: 502, code: "tracker_unavailable", message: DID_NOT_ANSWER });
    expect(result.message).not.toMatch(UPSTREAM_DETAIL);
    expect(since(from).map(line)).toEqual(["POST /issues/1/comments"]);
    expect(forgejo.comments(1)).toEqual(before);
  });

  test("a 429 answers the rate-limit sentence, sends one POST, and the comment list is unchanged", async () => {
    const before = forgejo.comments(1);
    forgejo.failWrites(429);
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/comment", { ...base, key: "1", body: "Reproduced on main." });
    expect(result).toEqual({ status: 429, code: "rate_limited", message: SLOW_DOWN_DEFAULT });
    expect(since(from).map(line)).toEqual(["POST /issues/1/comments"]);
    expect(forgejo.comments(1)).toEqual(before);
  });

  test("after the failure is switched off the same comment works", async () => {
    forgejo.failWrites(429, { retryAfter: "1" });
    await failed("POST", "/api/issues/item/comment", { ...base, key: "1", body: "Reproduced on main." });
    forgejo.failWrites(null);
    const from = forgejo.requests.length;
    expect(await comment("Reproduced on main.")).toMatchObject({ body: "Reproduced on main." });
    expect(writes(from)).toHaveLength(1);
    expect(forgejo.comments(1).map((row) => row.body)).toEqual(["Seen on staging.", "Reproduced on main."]);
  });
});

test.describe("react", () => {
  test("a 500 on an add answers 'did not answer', writes once, and stores nothing", async () => {
    forgejo.failWrites(500);
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "heart", on: true });
    expect(result).toEqual({ status: 502, code: "tracker_unavailable", message: DID_NOT_ANSWER });
    expect(result.message).not.toMatch(UPSTREAM_DETAIL);
    expect(writes(from).map(line)).toEqual(["POST /issues/1/reactions"]);
    expect(forgejo.reactions("issue", 1)).toEqual([]);
  });

  test("a 429 on an add answers the rate-limit sentence and writes once", async () => {
    forgejo.failWrites(429);
    const from = forgejo.requests.length;
    const result = await failed("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "heart", on: true });
    expect(result).toEqual({ status: 429, code: "rate_limited", message: SLOW_DOWN_DEFAULT });
    expect(writes(from).map(line)).toEqual(["POST /issues/1/reactions"]);
    expect(forgejo.reactions("issue", 1)).toEqual([]);
  });

  test("a 500 and a 429 on a comment's reaction are single writes to the comment's own path", async () => {
    const commentId = forgejo.comments(1)[0]?.id;
    expect(commentId).toBeDefined();
    const path = `POST /issues/comments/${commentId}/reactions`;
    for (const [status, expected] of [[500, DID_NOT_ANSWER], [429, SLOW_DOWN_DEFAULT]] as const) {
      forgejo.failWrites(status);
      const from = forgejo.requests.length;
      const result = await failed("POST", "/api/issues/item/react", { ...base, key: "1", comment_id: String(commentId), reaction: "heart", on: true });
      expect(result.message).toBe(expected);
      expect(writes(from).map(line)).toEqual([path]);
    }
    expect(forgejo.reactions("comment", commentId ?? 0)).toEqual([]);
  });

  test("a 500 and a 429 on removing a reaction send one DELETE and keep the reaction", async () => {
    await react(true);
    expect(forgejo.reactions("issue", 1)).toEqual([{ login: "grace", content: "heart" }]);
    for (const [status, expected] of [[500, DID_NOT_ANSWER], [429, SLOW_DOWN_DEFAULT]] as const) {
      forgejo.failWrites(status);
      const from = forgejo.requests.length;
      const result = await failed("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "heart", on: false });
      expect(result.message).toBe(expected);
      expect(writes(from).map(line)).toEqual(["DELETE /issues/1/reactions"]);
      expect(forgejo.reactions("issue", 1)).toEqual([{ login: "grace", content: "heart" }]);
    }
  });

  test("after the failure is switched off the same reaction works", async () => {
    forgejo.failWrites(500);
    await failed("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "heart", on: true });
    forgejo.failWrites(null);
    const from = forgejo.requests.length;
    const detail = await react(true);
    expect(detail.reactions).toEqual([{ content: "heart", count: 1 }]);
    expect(writes(from)).toHaveLength(1);
    expect(forgejo.reactions("issue", 1)).toEqual([{ login: "grace", content: "heart" }]);
  });
});

test("one failed write does not leave the service stuck: reads, then every write kind, work after it", async () => {
  forgejo.failWrites(500);
  await failed("POST", "/api/issues/item/create", { ...base, title: "First" });
  await failed("POST", "/api/issues/item/comment", { ...base, key: "1", body: "First" });
  await failed("POST", "/api/issues/item/react", { ...base, key: "1", reaction: "heart", on: true });
  forgejo.failWrites(null);
  const read = await service.api<{ key: string }>("GET", `/api/issues/item?tracker=forgejo&scope=${encodeURIComponent(SCOPE)}&key=1`);
  expect(read.key).toBe("1");
  expect(await create("First")).toMatchObject({ key: "3" });
  expect(await comment("First")).toMatchObject({ body: "First" });
  expect((await react(true)).reactions).toEqual([{ content: "heart", count: 1 }]);
});
