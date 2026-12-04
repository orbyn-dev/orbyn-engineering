import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import {
  DEFAULT_FORGEJO_ISSUES,
  startForgejoStandIn,
  type ForgejoIssueFixture,
  type ForgejoStandIn,
  type RecordedForgejoRequest,
} from "./forgejo-standin";

/**
 * R15, Forgejo issue edits through a real `orbynd` with `ORBYN_ISSUES=1`, against a stand-in Forgejo (`forgejo-standin.ts`) that the
 * debug-only `ORBYN_E2E_TRACKER_ORIGIN_FORGEJO` override points the reader at, with tokens kept in memory
 * (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The Forgejo is connected through the real connect route with the stand-in's own token;
 * the scope comes from the project's git remote, which names the connection's host. Every claim is read from the service's own routes
 * and from what the stand-in recorded and stores. No real Forgejo or Codeberg is contacted, so its field names and write answers stay
 * UNVERIFIED (docs/issues.md, "Forgejo as built").
 *
 * Covered: candidates, update (title, body, assignees, labels), state (close, reopen, a name the issue does not offer), and the cut-read
 * refusal (a stored body over 64 KiB, or more than 100 stored labels, refuses a write that replaces that set, with nothing written).
 * Not covered: the issue page's own pickers (this drives the routes), create, comment and react, and a real keychain.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(90_000);

const HOST = "https://forge.example.test";
const SCOPE = "acme/widgets";
const REFUSAL = "This Forgejo issue is longer than one read, so Orbyn only has part of it: writing it back would drop the rest. Change it in Forgejo.";

/** An issue whose stored body is past the 64 KiB one read keeps, and one that carries 101 labels, past the 100 it keeps. */
const longBody: ForgejoIssueFixture = { number: 3, title: "A very long report", body: "x".repeat(64 * 1024 + 100), state: "open", labels: [], assignees: [] };
const manyLabels: ForgejoIssueFixture = {
  number: 4,
  title: "Labelled everything",
  body: "Short.",
  state: "open",
  assignees: [],
  labels: Array.from({ length: 101 }, (_, index) => ({ id: 1000 + index, name: `extra-${index}`, color: "ededed" })),
};

let forgejo: ForgejoStandIn;
let service: Service;

test.beforeAll(async () => {
  forgejo = await startForgejoStandIn({ scope: SCOPE, issues: [...DEFAULT_FORGEJO_ISSUES, longBody, manyLabels] });
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: forgejo.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  // The project's own remote names the connection's host and the scope; the connection stores no scope of its own.
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
});
test.afterAll(async () => {
  await service?.stop();
  await forgejo?.stop();
});

/** What the stand-in was asked after `from`, oldest first, as `METHOD path` plus its query and body. */
const since = (from: number): RecordedForgejoRequest[] => forgejo.requests.slice(from);
const line = (request: RecordedForgejoRequest) => `${request.method} ${request.path.replace(`/api/v1/repos/${SCOPE}`, "")}`;
const failure = async (method: string, path: string, body?: unknown) => {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
};

interface Detail {
  tracker: string;
  scope: string;
  key: string;
  title: string;
  body: string;
  state: { category: string; name: string; close_reason: string | null };
  labels: { name: string }[];
  assignees: { login: string }[];
  states: { category: string; name: string }[] | null;
  comments: { body: string }[];
}

const qs = `tracker=forgejo&scope=${encodeURIComponent(SCOPE)}`;

test("connect stores the host with the real token and answers no token", async () => {
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: forgejo.token });
  expect(row).toMatchObject({ tracker: "forgejo", connected: true, host: HOST });
  expect(JSON.stringify(row)).not.toContain(forgejo.token);
  const listed = await service.api<{ tracker: string; connected: boolean }[]>("GET", "/api/issues/trackers");
  expect(listed.find((tracker) => tracker.tracker === "forgejo")?.connected).toBe(true);
  // Connecting reads nothing from the tracker.
  expect(forgejo.requests).toHaveLength(0);
});

test("candidates answers the repository's labels and people, read from the stand-in's own endpoints", async () => {
  const from = forgejo.requests.length;
  const candidates = await service.api<unknown>("GET", `/api/issues/candidates?${qs}`);
  expect(candidates).toEqual({
    labels: [
      { name: "bug", color: "d73a4a" },
      { name: "docs", color: "0075ca" },
      { name: "enhancement", color: "a2eeef" },
    ],
    // A person is addressed by login: the id is the login, the name is full_name when Forgejo reports one.
    assignees: [
      { login: "ada", name: "Ada Lovelace", id: "ada" },
      { login: "grace", name: null, id: "grace" },
      { login: "linus", name: "Linus T", id: "linus" },
    ],
    truncated: false,
  });
  expect(since(from).map((request) => `${line(request)} ${JSON.stringify(request.query)}`)).toEqual([
    'GET /labels {"page":"1","limit":"50"}',
    'GET /assignees {"page":"1","limit":"50"}',
  ]);
});

test("a candidates read for a scope outside the connection is refused and nothing is sent", async () => {
  const from = forgejo.requests.length;
  const message = await failure("GET", `/api/issues/candidates?tracker=forgejo&scope=${encodeURIComponent("other/place")}`);
  expect(message).toContain("400");
  expect(message).toContain("That scope is not part of this connection.");
  expect(since(from)).toHaveLength(0);
});

test("update writes the present fields: one PATCH for title, body and assignees, labels resolved to ids and put as the whole set", async () => {
  const from = forgejo.requests.length;
  const detail = await service.api<Detail>("POST", "/api/issues/item/update", {
    tracker: "forgejo",
    scope: SCOPE,
    key: "1",
    title: "Retry the queue on restart",
    body: "Edited body.",
    labels: ["docs"],
    assignees: ["grace"],
  });
  // The answer is the issue read back, so it carries the states and the comments a detail does.
  expect(detail).toMatchObject({ tracker: "forgejo", scope: SCOPE, key: "1", title: "Retry the queue on restart", body: "Edited body." });
  expect(detail.labels).toEqual([{ name: "docs" }]);
  expect(detail.assignees).toEqual([{ login: "grace" }]);
  expect(detail.states?.map((state) => state.name)).toEqual(["Open", "Closed"]);
  expect(detail.comments.map((comment) => comment.body)).toEqual(["Seen on staging."]);

  const made = since(from);
  // The stored issue is read first, then the label names, then the writes, then the read back.
  expect(made.map(line)).toEqual([
    "GET /issues/1",
    "GET /labels",
    "PATCH /issues/1",
    "PUT /issues/1/labels",
    "GET /issues/1",
    "GET /issues/1/comments",
    "GET /issues/1/timeline",
  ]);
  expect(made[2]?.body).toEqual({ title: "Retry the queue on restart", body: "Edited body.", assignees: ["grace"] });
  expect(made[3]?.body).toEqual({ labels: [2] });
  expect(made.every((request) => request.authorized)).toBe(true);

  // What the stand-in stores is what the service then reads.
  expect(forgejo.issue(1)).toMatchObject({ title: "Retry the queue on restart", body: "Edited body.", assignees: ["grace"], state: "open" });
  expect(forgejo.issue(1)?.labels.map((label) => label.name)).toEqual(["docs"]);
  const read = await service.api<Detail>("GET", `/api/issues/item?${qs}&key=1`);
  expect(read).toMatchObject({ title: "Retry the queue on restart", body: "Edited body." });
  expect(read.assignees).toEqual([{ login: "grace" }]);
});

test("an empty assignee list clears them, and a title alone reads nothing first and sends no label write", async () => {
  let from = forgejo.requests.length;
  const cleared = await service.api<Detail>("POST", "/api/issues/item/update", { tracker: "forgejo", scope: SCOPE, key: "1", assignees: [] });
  expect(cleared.assignees).toEqual([]);
  expect(since(from).map(line)).toEqual(["GET /issues/1", "PATCH /issues/1", "GET /issues/1", "GET /issues/1/comments", "GET /issues/1/timeline"]);
  expect(since(from)[1]?.body).toEqual({ assignees: [] });
  expect(forgejo.issue(1)?.assignees).toEqual([]);

  from = forgejo.requests.length;
  await service.api<Detail>("POST", "/api/issues/item/update", { tracker: "forgejo", scope: SCOPE, key: "1", title: "Retry the queue" });
  expect(since(from).map(line)).toEqual(["PATCH /issues/1", "GET /issues/1", "GET /issues/1/comments", "GET /issues/1/timeline"]);
  expect(since(from)[0]?.body).toEqual({ title: "Retry the queue" });
  expect(forgejo.issue(1)?.labels.map((label) => label.name)).toEqual(["docs"]);
});

test("an update that names a label the repository lacks, or nothing at all, is refused before any write", async () => {
  const from = forgejo.requests.length;
  const lacking = await failure("POST", "/api/issues/item/update", { tracker: "forgejo", scope: SCOPE, key: "1", labels: ["no-such-label"] });
  expect(lacking).toContain("400");
  expect(lacking).toContain("Forgejo has no label by one of the names given.");
  const nothing = await failure("POST", "/api/issues/item/update", { tracker: "forgejo", scope: SCOPE, key: "1" });
  expect(nothing).toContain("400");
  expect(nothing).toContain("Nothing to change");
  expect(since(from).filter((request) => request.method !== "GET")).toEqual([]);
  expect(forgejo.issue(1)?.labels.map((label) => label.name)).toEqual(["docs"]);
});

test("state closes and reopens with one PATCH each, and Forgejo stores no close reason", async () => {
  let from = forgejo.requests.length;
  const closed = await service.api<Detail>("POST", "/api/issues/item/state", { tracker: "forgejo", scope: SCOPE, key: "1", state: "Closed" });
  expect(closed.state).toEqual({ category: "closed", name: "Closed", close_reason: null });
  expect(since(from).filter((request) => request.method !== "GET").map((request) => [line(request), request.body])).toEqual([["PATCH /issues/1", { state: "closed" }]]);
  expect(forgejo.issue(1)?.state).toBe("closed");
  expect((await service.api<Detail>("GET", `/api/issues/item?${qs}&key=1`)).state.category).toBe("closed");

  from = forgejo.requests.length;
  const reopened = await service.api<Detail>("POST", "/api/issues/item/state", { tracker: "forgejo", scope: SCOPE, key: "1", state: "Open" });
  expect(reopened.state).toEqual({ category: "open", name: "Open", close_reason: null });
  expect(since(from).filter((request) => request.method !== "GET").map((request) => [line(request), request.body])).toEqual([["PATCH /issues/1", { state: "open" }]]);
  expect(forgejo.issue(1)?.state).toBe("open");
});

test("a close reason the person sends is not stored, and a state the issue does not offer sends nothing", async () => {
  let from = forgejo.requests.length;
  const closed = await service.api<Detail>("POST", "/api/issues/item/state", { tracker: "forgejo", scope: SCOPE, key: "1", state: "Closed", close_reason: "not_planned" });
  expect(closed.state).toMatchObject({ category: "closed", name: "Closed", close_reason: null });
  expect(since(from).filter((request) => request.method === "PATCH").map((request) => request.body)).toEqual([{ state: "closed" }]);
  await service.api("POST", "/api/issues/item/state", { tracker: "forgejo", scope: SCOPE, key: "1", state: "Open" });

  from = forgejo.requests.length;
  const unknown = await failure("POST", "/api/issues/item/state", { tracker: "forgejo", scope: SCOPE, key: "1", state: "Done" });
  expect(unknown).toContain("400");
  expect(unknown).toContain("That state is not one this issue offers.");
  expect(since(from).filter((request) => request.method !== "GET")).toEqual([]);
  expect(forgejo.issue(1)?.state).toBe("open");
});

test("a cut read refuses a write that would replace the set it cut, with nothing written", async () => {
  // The stand-in holds issue 3 with a body past 64 KiB: every copy the app can show is the cut form.
  const shown = await service.api<Detail>("GET", `/api/issues/item?${qs}&key=3`);
  expect(new TextEncoder().encode(shown.body).length).toBeLessThanOrEqual(64 * 1024);
  expect(shown.body.length).toBeLessThan(longBody.body.length);
  expect(forgejo.issue(3)?.body).toHaveLength(longBody.body.length);

  let from = forgejo.requests.length;
  const body = await failure("POST", "/api/issues/item/update", { tracker: "forgejo", scope: SCOPE, key: "3", body: "A short replacement." });
  expect(body).toContain("400");
  expect(body).toContain(REFUSAL);
  // It read the stored issue to know, and wrote nothing.
  expect(since(from).map(line)).toEqual(["GET /issues/3"]);
  expect(forgejo.issue(3)?.body).toHaveLength(longBody.body.length);

  // Issue 4 carries 101 labels, one past what a read keeps: replacing the label set is refused the same way.
  from = forgejo.requests.length;
  const labels = await failure("POST", "/api/issues/item/update", { tracker: "forgejo", scope: SCOPE, key: "4", labels: ["bug"] });
  expect(labels).toContain("400");
  expect(labels).toContain(REFUSAL);
  expect(since(from).map(line)).toEqual(["GET /issues/4"]);
  expect(forgejo.issue(4)?.labels).toHaveLength(101);
});

test("the stand-in answered every request it was sent, and the token is in none of them", async () => {
  expect(forgejo.requests.length).toBeGreaterThan(0);
  expect(forgejo.requests.every((request) => request.authorized)).toBe(true);
  expect(forgejo.requests.filter((request) => request.status === 404)).toEqual([]);
  expect(JSON.stringify(forgejo.requests)).not.toContain(forgejo.token);
});
