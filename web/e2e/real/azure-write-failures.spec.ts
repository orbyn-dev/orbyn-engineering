import { isAzureWiqlRead } from "./service/azureRequests";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import {
  AZURE_STANDIN_TOKEN,
  STANDIN_WRITE_FAILURE_DETAIL,
  startAzureStandIn,
  type AzureStandIn,
  type RecordedRequest,
  type WriteFailureOptions,
} from "./tracker-standin";

/**
 * R15 (Azure DevOps): failing and rate-limited writes through a real `orbynd` with `ORBYN_ISSUES=1` and the Azure DevOps
 * stand-in (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_AZURE`. The PAT goes into the in-memory
 * credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`), never the keychain. No browser: every call is `service.api` on loopback.
 *
 * Real: the service process, its HTTP routes (`POST /api/issues/item/create`, `/comment`, `/react`), the Azure DevOps
 * client's status mapping (`failure` in `azure.rs`) and the way the service turns a core error into the HTTP answer
 * (`crates/orbynd/src/http/error.rs`: a status and a `{ code, message }` body).
 * Stand-in: the Azure DevOps server. `failWrites(status, options)` makes every write (POST, PATCH, PUT or DELETE, never
 * the WIQL read) answer that failure without applying it, and still records the request and its body. Reads stay normal.
 *
 * Covered, per failure (HTTP 500; 429 with no `Retry-After`, with `30`, with `150` and with an HTTP date):
 * - create: the answer's status, code and exact sentence, exactly one create POST seen, nothing stored, and the same call
 *   working once the failure is off (500 says the issue was possibly created; a rate limit does not);
 * - comment: the same, with the comments of the work item unchanged, in the tracker and in the service's own read;
 * - react (comments only on Azure DevOps): adding and taking back, exactly one PUT or DELETE seen, the held reactions
 *   unchanged, and the same call working once the failure is off;
 * - the token, and the tracker's own failure text, appear in no error body the service returned and in no path, query or body
 *   the stand-in recorded.
 * Not covered: the service's own log (the launcher inherits its stderr, so a spec cannot read it), edits, a failed read
 * after a successful write, a cut connection or a timeout, and a real Azure DevOps server.
 *
 * Every test makes its own work item, switches the failure off in `afterEach`, and compares against state it captured
 * itself, so none depends on another having run.
 */

const SCOPE = "acme/Orbyn";
const WORK_ITEMS = "/acme/Orbyn/_apis/wit/workitems";
const BASIC_HEADER_VALUE = Buffer.from(`:${AZURE_STANDIN_TOKEN}`).toString("base64");

interface Comment {
  id: string;
  author?: { login: string } | null;
  body: string;
  created_at: string;
}

interface Detail {
  tracker: string;
  scope: string;
  key: string;
  title: string;
  comments: Comment[];
  comment_count: number;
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

const UNAVAILABLE_CREATE = "Azure DevOps did not answer, so the issue was possibly created. Re-read the list before writing it again.";
const UNAVAILABLE = "Azure DevOps did not answer.";
const slow = (when: string) => `Azure DevOps asked us to slow down. Try again ${when}.`;

const CASES: FailureCase[] = [
  { name: "HTTP 500", status: 500, http: 502, code: "tracker_unavailable", create: UNAVAILABLE_CREATE, other: UNAVAILABLE },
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
];

let service: Service;
let azure: AzureStandIn;

test.beforeAll(async () => {
  azure = await startAzureStandIn();
  ({ service } = await startProject({
    issues: true,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_AZURE: azure.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));
  const connected = await service.api<{ tracker: string; connected: boolean; scope?: string | null }>(
    "POST",
    "/api/issues/trackers/azure_devops/connect",
    { host: "https://dev.azure.com", scope: SCOPE, token: AZURE_STANDIN_TOKEN },
  );
  expect(connected).toMatchObject({ tracker: "azure_devops", connected: true, scope: SCOPE });
});
test.afterEach(() => {
  azure.failWrites(null);
});
test.afterAll(async () => {
  await service?.stop();
  await azure?.stop();
});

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

const createItem = (input: Record<string, unknown>) =>
  service.api<Detail>("POST", "/api/issues/item/create", { tracker: "azure_devops", scope: SCOPE, ...input });
const failCreate = (title: string) => fail("POST", "/api/issues/item/create", { tracker: "azure_devops", scope: SCOPE, title });
const comment = (key: string, body: string) =>
  service.api<Comment>("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key, body });
const failComment = (key: string, body: string) =>
  fail("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key, body });
const reactBody = (key: string, commentId: string, on: boolean) => ({
  tracker: "azure_devops",
  scope: SCOPE,
  key,
  comment_id: commentId,
  reaction: "thumbs_up",
  on,
});
const react = (key: string, commentId: string, on: boolean) =>
  service.api<Detail>("POST", "/api/issues/item/react", reactBody(key, commentId, on));
const failReact = (key: string, commentId: string, on: boolean) => fail("POST", "/api/issues/item/react", reactBody(key, commentId, on));
const readItem = (key: string) =>
  service.api<Detail>("GET", `/api/issues/item?tracker=azure_devops&scope=${encodeURIComponent(SCOPE)}&key=${encodeURIComponent(key)}`);
const held = (key: string) => azure.state.issues.find((issue) => issue.id === Number(key));

/** The writes the stand-in saw after `from`: everything but a read, and the WIQL read that is a POST. */
const writesSince = (from: number): RecordedRequest[] =>
  azure.requests.slice(from).filter((request) => request.method !== "GET" && !isAzureWiqlRead(SCOPE, request));

async function ownItem(title: string): Promise<string> {
  return (await createItem({ title })).key;
}

/** What the person is shown and what the stand-in saw must never carry the token or the tracker's own words. */
function expectNoLeak(...answers: Failed[]): void {
  for (const answer of answers) {
    expect(answer.text).not.toContain(AZURE_STANDIN_TOKEN);
    expect(answer.text).not.toContain(BASIC_HEADER_VALUE);
    expect(answer.text).not.toContain(STANDIN_WRITE_FAILURE_DETAIL);
    expect(answer.text).not.toContain("StandInWriteFailure");
  }
  const seen = JSON.stringify([azure.requests, azure.bodies]);
  expect(seen).not.toContain(AZURE_STANDIN_TOKEN);
  expect(seen).not.toContain(BASIC_HEADER_VALUE);
  expect(azure.requests.every((request) => request.authorized)).toBe(true);
}

for (const failing of CASES) {
  test.describe(failing.name, () => {
    test("a create answers the sentence, sends one create POST, stores nothing, and works once the failure is off", async () => {
      const itemsBefore = azure.state.issues.map((issue) => issue.id);
      const failedBefore = azure.failedWrites.length;
      const bodiesBefore = azure.bodies.length;
      const requestsBefore = azure.requests.length;
      azure.failWrites(failing.status, failing.options);

      const answer = await failCreate("Create under failure");

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.create });
      const writes = writesSince(requestsBefore);
      expect(writes).toHaveLength(1);
      expect(writes[0]).toMatchObject({ method: "POST", path: `${WORK_ITEMS}/$Issue`, authorized: true });
      expect(azure.failedWrites.slice(failedBefore)).toEqual(writes);
      // The failed create still sends exactly the title and default attribution.
      const sent = azure.bodies.slice(bodiesBefore).filter((sent) => !isAzureWiqlRead(SCOPE, sent));
      expect(sent).toHaveLength(1);
      expect(sent[0]?.body).toEqual([
        { op: "add", path: "/fields/System.Title", value: "Create under failure" },
        { op: "add", path: "/fields/System.Description", value: "Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)" },
      ]);
      expect(azure.state.issues.map((issue) => issue.id)).toEqual(itemsBefore);

      // Off again: the same call is one more create POST and the work item exists.
      azure.failWrites(null);
      const resumed = azure.requests.length;
      const created = await createItem({ title: "Create under failure" });
      expect(writesSince(resumed)).toHaveLength(1);
      expect(azure.failedWrites.slice(failedBefore)).toHaveLength(1);
      expect(created).toMatchObject({ tracker: "azure_devops", scope: SCOPE, title: "Create under failure", comments: [] });
      expect(azure.state.issues).toHaveLength(itemsBefore.length + 1);
      expect(held(created.key)).toMatchObject({ title: "Create under failure" });

      expectNoLeak(answer);
    });

    test("a comment answers the sentence, sends one comment POST, leaves the comments as they were, and works once the failure is off", async () => {
      const key = await ownItem("Comment under failure");
      const first = await comment(key, "One that exists.");
      const commentsBefore = JSON.stringify(held(key)?.comments);
      const failedBefore = azure.failedWrites.length;
      const bodiesBefore = azure.bodies.length;
      const requestsBefore = azure.requests.length;
      azure.failWrites(failing.status, failing.options);

      const answer = await failComment(key, "Never stored.");

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      const writes = writesSince(requestsBefore);
      expect(writes).toHaveLength(1);
      expect(writes[0]).toMatchObject({ method: "POST", path: `/acme/Orbyn/_apis/wit/workItems/${key}/comments`, authorized: true });
      expect(azure.failedWrites.slice(failedBefore)).toEqual(writes);
      expect(azure.bodies.slice(bodiesBefore).filter((sent) => !isAzureWiqlRead(SCOPE, sent)).map((sent) => sent.body)).toEqual([{ text: "Never stored." }]);
      // Unchanged in the tracker, and in what the service lists (reads still work while writes fail).
      expect(JSON.stringify(held(key)?.comments)).toBe(commentsBefore);
      const read = await readItem(key);
      expect(read.comments.map((row) => row.id)).toEqual([first.id]);
      expect(read.comment_count).toBe(1);

      azure.failWrites(null);
      const resumed = azure.requests.length;
      const written = await comment(key, "Stored now.");
      expect(writesSince(resumed)).toHaveLength(1);
      expect(written).toMatchObject({ body: "Stored now." });
      expect((await readItem(key)).comments.map((row) => [row.id, row.body])).toEqual([
        [first.id, "One that exists."],
        [written.id, "Stored now."],
      ]);

      expectNoLeak(answer);
    });

    test("adding a reaction answers the sentence, sends one PUT, holds no reaction, and works once the failure is off", async () => {
      const key = await ownItem("React under failure");
      const written = await comment(key, "React to this.");
      const marker = `${key}:${written.id}:like`;
      const path = `/acme/Orbyn/_apis/wit/workItems/${key}/comments/${written.id}/reactions/like`;
      const heldBefore = [...azure.reactions].sort();
      const failedBefore = azure.failedWrites.length;
      const requestsBefore = azure.requests.length;
      azure.failWrites(failing.status, failing.options);

      const answer = await failReact(key, written.id, true);

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      const writes = writesSince(requestsBefore);
      expect(writes).toHaveLength(1);
      expect(writes[0]).toMatchObject({ method: "PUT", path, authorized: true });
      expect(azure.failedWrites.slice(failedBefore)).toEqual(writes);
      expect([...azure.reactions].sort()).toEqual(heldBefore);
      expect(azure.reactions.has(marker)).toBe(false);

      azure.failWrites(null);
      const resumed = azure.requests.length;
      const added = await react(key, written.id, true);
      expect(writesSince(resumed)).toHaveLength(1);
      expect(added).toMatchObject({ tracker: "azure_devops", scope: SCOPE, key });
      expect(azure.reactions.has(marker)).toBe(true);

      expectNoLeak(answer);
    });

    test("taking a reaction back answers the sentence, sends one DELETE, keeps the reaction, and works once the failure is off", async () => {
      const key = await ownItem("Unreact under failure");
      const written = await comment(key, "Reacted to.");
      await react(key, written.id, true);
      const marker = `${key}:${written.id}:like`;
      const path = `/acme/Orbyn/_apis/wit/workItems/${key}/comments/${written.id}/reactions/like`;
      expect(azure.reactions.has(marker)).toBe(true);
      const failedBefore = azure.failedWrites.length;
      const requestsBefore = azure.requests.length;
      azure.failWrites(failing.status, failing.options);

      const answer = await failReact(key, written.id, false);

      expect(answer).toMatchObject({ status: failing.http, code: failing.code, message: failing.other });
      const writes = writesSince(requestsBefore);
      expect(writes).toHaveLength(1);
      expect(writes[0]).toMatchObject({ method: "DELETE", path, authorized: true });
      expect(azure.failedWrites.slice(failedBefore)).toEqual(writes);
      expect(azure.reactions.has(marker)).toBe(true);

      azure.failWrites(null);
      const resumed = azure.requests.length;
      await react(key, written.id, false);
      expect(writesSince(resumed)).toHaveLength(1);
      expect(azure.reactions.has(marker)).toBe(false);

      expectNoLeak(answer);
    });
  });
}
