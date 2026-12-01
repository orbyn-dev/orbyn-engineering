import { randomUUID } from "node:crypto";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import {
  LINEAR_STANDIN_TOKEN,
  STANDIN_WRITE_FAILURE_DETAIL,
  startLinearStandIn,
  type LinearIssueFixture,
  type LinearStandIn,
  type RecordedRequest,
  type WriteFailureOptions,
} from "./tracker-standin";

/**
 * R15 (Linear): failing and rate-limited writes through a real `orbynd` with `ORBYN_ISSUES=1` and the Linear stand-in
 * (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_LINEAR`. The API key goes into the in-memory
 * credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`), never the keychain. No browser: every call is `service.api` on loopback.
 *
 * Real: the service process, its HTTP routes (`POST /api/issues/item/create`, `/comment`, `/react`), the Linear client's
 * status mapping and GraphQL `errors` reading (`failure` and `graphql_failure` in `linear.rs`) and the way the service turns a
 * core error into the HTTP answer (`crates/orbynd/src/http/error.rs`: a status and a `{ code, message }` body).
 * Stand-in: Linear. `failWrites(status, options)` makes every GraphQL request whose document is a mutation answer that
 * failure without applying it, and still records it with its variables. Queries stay normal. Linear reports a rate limit two
 * ways and the service reads both, so both are covered: the HTTP status itself (`form: "http"`) and a 200 whose `errors` array
 * has the kind `RATELIMITED` (`form: "errors"`, which also carries `INTERNAL_SERVER_ERROR` for the 500 case).
 *
 * Covered, per failure (HTTP 500; a 200 with an internal-error kind; HTTP 429 with no `Retry-After`, with `30`, with `150` and
 * with an HTTP date; a 200 with a `RATELIMITED` kind with no `Retry-After` and with `30`):
 * - create: the answer's status, code and exact sentence, the lookups then exactly one `OrbynIssueCreate`, nothing stored,
 *   and the same call working once the failure is off (an unanswered create says the issue was possibly created; a rate
 *   limit does not);
 * - comment: the same, with one `OrbynCommentCreate` and the comments of the issue unchanged;
 * - react on the issue, adding and taking back, and on a comment (for the 500 and the plain 429 only): the lookups then
 *   exactly one `OrbynReactionCreate` or `OrbynReactionDelete`, the stored reactions unchanged, and the same call working once
 *   the failure is off;
 * - the token, and the tracker's own failure text, appear in no error body the service returned and in no path, query or
 *   variables the stand-in recorded.
 * Not covered: the service's own log (the launcher inherits its stderr, so a spec cannot read it), edits and state moves, a
 * failed read after a successful write, a cut connection or a timeout, and the real api.linear.app.
 *
 * Every test makes its own issue, switches the failure off in `afterEach`, and compares against state it captured itself,
 * so none depends on another having run.
 */

const SCOPE = "ENG";
const VIEWER = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const THUMBS_UP = "👍";

interface IssueAnswer {
  tracker: string;
  scope: string;
  key: string;
  title: string;
  comments: { id: string; body: string; author?: { login: string } | null; created_at: string }[];
  reactions?: { content: string; count: number }[] | null;
}

interface CommentAnswer {
  id: string;
  body: string;
  author?: { login: string } | null;
  created_at: string;
}

interface Failed {
  status: number;
  code: string;
  message: string;
  text: string;
}

interface FailureCase {
  name: string;
  status: 500 | 429;
  options?: WriteFailureOptions;
  http: number;
  code: string;
  /** The sentence a create answers. */
  create: string;
  /** The sentence a comment or a reaction answers. */
  other: string;
}

const UNAVAILABLE_CREATE = "Linear did not answer, so the issue was possibly created. Re-read the list before writing it again.";
const UNAVAILABLE = "Linear did not answer.";
const slow = (when: string) => `Linear asked us to slow down. Try again ${when}.`;

const CASES: FailureCase[] = [
  { name: "HTTP 500", status: 500, http: 502, code: "tracker_unavailable", create: UNAVAILABLE_CREATE, other: UNAVAILABLE },
  {
    name: "a 200 with an internal-error kind",
    status: 500,
    options: { form: "errors" },
    http: 502,
    code: "tracker_unavailable",
    create: UNAVAILABLE_CREATE,
    other: UNAVAILABLE,
  },
  { name: "HTTP 429 with no Retry-After", status: 429, http: 429, code: "rate_limited", create: slow("in a minute"), other: slow("in a minute") },
  {
    name: "HTTP 429 with Retry-After 30",
    status: 429,
    options: { retryAfter: "30" },
    http: 429,
    code: "rate_limited",
    create: slow("in 30 seconds"),
    other: slow("in 30 seconds"),
  },
  {
    name: "HTTP 429 with Retry-After 150",
    status: 429,
    options: { retryAfter: "150" },
    http: 429,
    code: "rate_limited",
    create: slow("in 3 minutes"),
    other: slow("in 3 minutes"),
  },
  {
    name: "HTTP 429 with an HTTP-date Retry-After",
    status: 429,
    options: { retryAfter: "Wed, 21 Oct 2026 07:28:00 GMT" },
    http: 429,
    code: "rate_limited",
    create: slow("in a minute"),
    other: slow("in a minute"),
  },
  {
    name: "a 200 with a RATELIMITED kind and no Retry-After",
    status: 429,
    options: { form: "errors" },
    http: 429,
    code: "rate_limited",
    create: slow("in a minute"),
    other: slow("in a minute"),
  },
  {
    name: "a 200 with a RATELIMITED kind and Retry-After 30",
    status: 429,
    options: { form: "errors", retryAfter: "30" },
    http: 429,
    code: "rate_limited",
    create: slow("in 30 seconds"),
    other: slow("in 30 seconds"),
  },
];

let service: Service;
let linear: LinearStandIn;
let counter = 0;

const unique = (label: string) => `${label} ${Date.now().toString(36)}-${++counter}`;
const since = (from: number): RecordedRequest[] => linear.requests.slice(from);
const operationsSince = (from: number) => since(from).map((request) => request.operation);
const withOperation = (from: number, operation: string) => since(from).filter((request) => request.operation === operation);

/** The call must fail; the answer is the status and the `{ code, message }` body the service sent. */
async function fail(method: string, path: string, body?: unknown): Promise<Failed> {
  let answer: unknown;
  try {
    answer = await service.api(method, path, body);
  } catch (error) {
    const text = (error as Error).message;
    const match = /^\S+ \S+: (\d{3}) ([\s\S]*)$/.exec(text);
    const parsed = JSON.parse(match?.[2] ?? "{}") as { code?: string; message?: string };
    return { status: Number(match?.[1] ?? 0), code: parsed.code ?? "", message: parsed.message ?? "", text };
  }
  throw new Error(`${method} ${path} was expected to fail but answered ${JSON.stringify(answer)}`);
}

const itemPath = (key: string) => `/api/issues/item?tracker=linear&scope=${SCOPE}&key=${key}`;
const createBody = (title: string) => ({ tracker: "linear", scope: SCOPE, title });
const commentBody = (key: string, body: string) => ({ tracker: "linear", scope: SCOPE, key, body });
const reactBody = (key: string, on: boolean, extra: Record<string, unknown> = {}) => ({
  tracker: "linear",
  scope: SCOPE,
  key,
  reaction: "thumbs_up",
  on,
  ...extra,
});

/** One fresh issue in the stand-in, numbered the way a create would number it, so no test depends on another's issues. */
function seedIssue(options: { comments?: LinearIssueFixture["comments"]; reactions?: LinearIssueFixture["reactions"] } = {}): LinearIssueFixture {
  const next = linear.state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
  const issue: LinearIssueFixture = {
    id: randomUUID(),
    key: `${SCOPE}-${next}`,
    title: unique("Seeded"),
    body: "Seeded for a write failure test.",
    state: "Todo",
    labels: [],
    assignee: null,
    author: VIEWER,
    createdAt: "2026-11-10T00:00:00Z",
    updatedAt: "2026-11-10T00:00:00Z",
    comments: options.comments ?? [],
    reactions: options.reactions ?? [],
  };
  linear.state.issues.push(issue);
  return issue;
}

const stored = (key: string) => linear.state.issues.find((issue) => issue.key === key);

/** What the person is shown and what the stand-in saw must never carry the token or the tracker's own words. */
function expectNoLeak(...answers: Failed[]): void {
  for (const answer of answers) {
    expect(answer.text).not.toContain(LINEAR_STANDIN_TOKEN);
    expect(answer.text).not.toContain(STANDIN_WRITE_FAILURE_DETAIL);
    expect(answer.text).not.toContain("INTERNAL_SERVER_ERROR");
    expect(answer.text).not.toContain("RATELIMITED");
  }
  expect(JSON.stringify(linear.requests)).not.toContain(LINEAR_STANDIN_TOKEN);
  expect(linear.requests.every((request) => request.authorized)).toBe(true);
}

test.beforeAll(async () => {
  linear = await startLinearStandIn();
  ({ service } = await startProject({
    issues: true,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));
  const connected = await service.api<{ tracker: string; connected: boolean; scope?: string | null }>(
    "POST",
    "/api/issues/trackers/linear/connect",
    { scope: SCOPE, token: LINEAR_STANDIN_TOKEN },
  );
  expect(connected).toMatchObject({ tracker: "linear", connected: true, scope: SCOPE });
});
test.afterEach(() => {
  linear.failWrites(null);
});
test.afterAll(async () => {
  await service?.stop();
  await linear?.stop();
});

for (const failing of CASES) {
  test.describe(failing.name, () => {
    test("a create answers the sentence, sends one issueCreate, stores nothing, and works once the failure is off", async () => {
      const title = unique("Create under failure");
      const issuesBefore = linear.state.issues.map((issue) => issue.key);
      const failedBefore = linear.failedWrites.length;
      const from = linear.requests.length;
      linear.failWrites(failing.status, failing.options);

      const answer = await fail("POST", "/api/issues/item/create", createBody(title));

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.create });
      // The lookup, then exactly one mutation, with the person's text only as a variable.
      expect(operationsSince(from)).toEqual(["OrbynTeamId", "OrbynIssueCreate"]);
      const mutations = withOperation(from, "OrbynIssueCreate");
      expect(mutations).toHaveLength(1);
      expect(mutations[0]).toMatchObject({ method: "POST", path: "/graphql", authorized: true });
      expect(mutations[0]?.variables).toMatchObject({ input: { title } });
      expect(linear.failedWrites.slice(failedBefore)).toEqual(mutations);
      expect(linear.state.issues.map((issue) => issue.key)).toEqual(issuesBefore);

      // Off again: the same call is one more issueCreate and the issue exists.
      linear.failWrites(null);
      const resumed = linear.requests.length;
      const created = await service.api<IssueAnswer>("POST", "/api/issues/item/create", createBody(title));
      expect(withOperation(resumed, "OrbynIssueCreate")).toHaveLength(1);
      expect(linear.failedWrites.slice(failedBefore)).toHaveLength(1);
      expect(created).toMatchObject({ tracker: "linear", scope: SCOPE, title, comments: [] });
      expect(linear.state.issues).toHaveLength(issuesBefore.length + 1);
      expect(stored(created.key)).toMatchObject({ title });

      expectNoLeak(answer);
    });

    test("a comment answers the sentence, sends one commentCreate, leaves the comments as they were, and works once the failure is off", async () => {
      const issue = seedIssue();
      const first = unique("Exists");
      const existing = await service.api<CommentAnswer>("POST", "/api/issues/item/comment", commentBody(issue.key, first));
      const commentsBefore = JSON.stringify(stored(issue.key)?.comments);
      const failedBefore = linear.failedWrites.length;
      const from = linear.requests.length;
      const lost = unique("Never stored");
      linear.failWrites(failing.status, failing.options);

      const answer = await fail("POST", "/api/issues/item/comment", commentBody(issue.key, lost));

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynCommentCreate"]);
      const mutations = withOperation(from, "OrbynCommentCreate");
      expect(mutations).toHaveLength(1);
      expect(mutations[0]?.variables).toEqual({ input: { issueId: issue.id, body: lost } });
      expect(linear.failedWrites.slice(failedBefore)).toEqual(mutations);
      // Unchanged in the tracker, and in what the service lists (reads still work while writes fail).
      expect(JSON.stringify(stored(issue.key)?.comments)).toBe(commentsBefore);
      expect((await service.api<IssueAnswer>("GET", itemPath(issue.key))).comments.map((row) => row.id)).toEqual([existing.id]);

      linear.failWrites(null);
      const resumed = linear.requests.length;
      const written = await service.api<CommentAnswer>("POST", "/api/issues/item/comment", commentBody(issue.key, lost));
      expect(withOperation(resumed, "OrbynCommentCreate")).toHaveLength(1);
      expect(written.body).toBe(lost);
      expect((await service.api<IssueAnswer>("GET", itemPath(issue.key))).comments.map((row) => [row.id, row.body])).toEqual([
        [existing.id, first],
        [written.id, lost],
      ]);

      expectNoLeak(answer);
    });

    test("adding a reaction to the issue answers the sentence, sends one reactionCreate, stores none, and works once the failure is off", async () => {
      const issue = seedIssue();
      const failedBefore = linear.failedWrites.length;
      const from = linear.requests.length;
      linear.failWrites(failing.status, failing.options);

      const answer = await fail("POST", "/api/issues/item/react", reactBody(issue.key, true));

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynReactionCreate"]);
      const mutations = withOperation(from, "OrbynReactionCreate");
      expect(mutations).toHaveLength(1);
      expect(mutations[0]?.variables).toEqual({ input: { issueId: issue.id, emoji: THUMBS_UP } });
      expect(linear.failedWrites.slice(failedBefore)).toEqual(mutations);
      expect(stored(issue.key)?.reactions).toEqual([]);

      linear.failWrites(null);
      const resumed = linear.requests.length;
      const added = await service.api<IssueAnswer>("POST", "/api/issues/item/react", reactBody(issue.key, true));
      expect(withOperation(resumed, "OrbynReactionCreate")).toHaveLength(1);
      expect(added.reactions).toEqual([{ content: THUMBS_UP, count: 1 }]);
      expect(stored(issue.key)?.reactions?.map((row) => [row.emoji, row.userId])).toEqual([[THUMBS_UP, VIEWER]]);

      expectNoLeak(answer);
    });

    test("taking a reaction back answers the sentence, sends one reactionDelete, keeps the reaction, and works once the failure is off", async () => {
      const own = { id: `r-${randomUUID()}`, emoji: THUMBS_UP, userId: VIEWER };
      const issue = seedIssue({ reactions: [own] });
      const failedBefore = linear.failedWrites.length;
      const from = linear.requests.length;
      linear.failWrites(failing.status, failing.options);

      const answer = await fail("POST", "/api/issues/item/react", reactBody(issue.key, false));

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynIssueReactions", "OrbynViewer", "OrbynReactionDelete"]);
      const mutations = withOperation(from, "OrbynReactionDelete");
      expect(mutations).toHaveLength(1);
      expect(mutations[0]?.variables).toEqual({ id: own.id });
      expect(linear.failedWrites.slice(failedBefore)).toEqual(mutations);
      expect(stored(issue.key)?.reactions?.map((row) => row.id)).toEqual([own.id]);

      linear.failWrites(null);
      const resumed = linear.requests.length;
      const removed = await service.api<IssueAnswer>("POST", "/api/issues/item/react", reactBody(issue.key, false));
      expect(withOperation(resumed, "OrbynReactionDelete")).toHaveLength(1);
      expect(removed.reactions ?? []).toEqual([]);
      expect(stored(issue.key)?.reactions).toEqual([]);

      expectNoLeak(answer);
    });
  });
}

test.describe("a reaction on a comment", () => {
  for (const failing of CASES.slice(0, 1).concat(CASES.slice(2, 3))) {
    test(`${failing.name}: one reactionCreate, none stored, and it works once the failure is off`, async () => {
      const commentId = `c-${randomUUID()}`;
      const issue = seedIssue({ comments: [{ id: commentId, body: unique("Reactable"), author: VIEWER, createdAt: "2026-11-11T00:00:00Z" }] });
      const rows = () => stored(issue.key)?.comments.find((row) => row.id === commentId)?.reactions ?? [];
      const failedBefore = linear.failedWrites.length;
      const from = linear.requests.length;
      linear.failWrites(failing.status, failing.options);

      const answer = await fail("POST", "/api/issues/item/react", reactBody(issue.key, true, { comment_id: commentId }));

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynCommentRef", "OrbynReactionCreate"]);
      const mutations = withOperation(from, "OrbynReactionCreate");
      expect(mutations).toHaveLength(1);
      expect(mutations[0]?.variables).toEqual({ input: { commentId, emoji: THUMBS_UP } });
      expect(linear.failedWrites.slice(failedBefore)).toEqual(mutations);
      expect(rows()).toEqual([]);

      linear.failWrites(null);
      const resumed = linear.requests.length;
      await service.api<IssueAnswer>("POST", "/api/issues/item/react", reactBody(issue.key, true, { comment_id: commentId }));
      expect(withOperation(resumed, "OrbynReactionCreate")).toHaveLength(1);
      expect(rows().map((row) => [row.emoji, row.userId])).toEqual([[THUMBS_UP, VIEWER]]);

      expectNoLeak(answer);
    });
  }
});
