import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import {
  DEFAULT_GITLAB_ISSUES,
  startGitLabStandIn,
  type GitLabIssueFixture,
  type GitLabStandIn,
  type RecordedGitLabRequest,
} from "./gitlab-standin";

/**
 * R15, GitLab issue edits through a real `orbynd` with `ORBYN_ISSUES=1`, against a stand-in GitLab (`gitlab-standin.ts`) that the
 * debug-only `ORBYN_E2E_TRACKER_ORIGIN_GITLAB` override points the reader at, with tokens kept in memory
 * (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The GitLab is connected through the real connect route with the stand-in's own token;
 * the scope (a project path) comes from the project's git remote, which names the connection's host. Every claim is read from the
 * service's own routes and from what the stand-in recorded and stores. No real GitLab is contacted, so its field names and write
 * answers stay UNVERIFIED (docs/issues.md, "GitLab as built").
 *
 * Covered: candidates, update (title, body, labels as one comma-joined value, assignees by numeric id), state (close, reopen, a name
 * the issue does not offer, a close reason GitLab does not keep), and the cut-read refusal (a stored description over 64 KiB, more than
 * 100 stored labels or more than 50 stored assignees refuse a write that replaces that set, with nothing written).
 * Not covered: the issue page's own pickers (this drives the routes), create, comment and react, and a real keychain.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(90_000);

const HOST = "https://gitlab.example.test";
const SCOPE = "acme/widgets";

/** An issue whose stored description is past the 64 KiB one read keeps, one with 101 labels (the read keeps 100) and one with 51 assignees (it keeps 50). */
const longBody: GitLabIssueFixture = { iid: 3, title: "A very long report", description: "x".repeat(64 * 1024 + 100), state: "opened", labels: [], assignees: [] };
const manyLabels: GitLabIssueFixture = {
  iid: 4,
  title: "Labelled everything",
  description: "Short.",
  state: "opened",
  assignees: [],
  labels: Array.from({ length: 101 }, (_, index) => `extra-${index}`),
};
const manyAssignees: GitLabIssueFixture = {
  iid: 5,
  title: "Everyone is on it",
  description: "Short.",
  state: "opened",
  labels: [],
  assignees: Array.from({ length: 51 }, (_, index) => 2000 + index),
};

const CUT_DESCRIPTION =
  "This GitLab description is longer than one read, so Orbyn only has its first 64 KiB: writing it back would drop the rest. Edit it in GitLab.";
const CUT_LABELS =
  "This GitLab issue has more labels than one read, so Orbyn only has the first 100: writing the set back would drop the rest. Change them in GitLab.";
const CUT_ASSIGNEES =
  "This GitLab issue has more assignees than one read, so Orbyn only has the first 50: writing the set back would drop the rest. Change them in GitLab.";

let gitlab: GitLabStandIn;
let service: Service;

test.beforeAll(async () => {
  gitlab = await startGitLabStandIn({ scope: SCOPE, issues: [...DEFAULT_GITLAB_ISSUES, longBody, manyLabels, manyAssignees] });
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  // The project's own remote names the connection's host and the scope; the connection stores no scope of its own.
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
});
test.afterAll(async () => {
  await service?.stop();
  await gitlab?.stop();
});

/** What the stand-in was asked after `from`, oldest first. */
const since = (from: number): RecordedGitLabRequest[] => gitlab.requests.slice(from);
const line = (request: RecordedGitLabRequest) => `${request.method} ${request.path.replace(gitlab.prefix, "")}`;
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

const qs = `tracker=gitlab&scope=${encodeURIComponent(SCOPE)}`;
const update = (fields: Record<string, unknown>, key = "1") => service.api<Detail>("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key, ...fields });
const setState = (state: string, closeReason?: string, key = "1") =>
  service.api<Detail>("POST", "/api/issues/item/state", { tracker: "gitlab", scope: SCOPE, key, state, ...(closeReason ? { close_reason: closeReason } : {}) });

test("connect stores the host with the real token and answers no token", async () => {
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/gitlab/connect", { host: HOST, token: gitlab.token });
  expect(row).toMatchObject({ tracker: "gitlab", connected: true, host: HOST });
  expect(JSON.stringify(row)).not.toContain(gitlab.token);
  const listed = await service.api<{ tracker: string; connected: boolean }[]>("GET", "/api/issues/trackers");
  expect(listed.find((tracker) => tracker.tracker === "gitlab")?.connected).toBe(true);
  // Connecting reads nothing from the tracker.
  expect(gitlab.requests).toHaveLength(0);
});

test("candidates answers the project's labels and members, read from the stand-in's own endpoints", async () => {
  const from = gitlab.requests.length;
  const candidates = await service.api<unknown>("GET", `/api/issues/candidates?${qs}`);
  expect(candidates).toEqual({
    labels: [
      { name: "bug", color: "#d73a4a" },
      { name: "docs", color: "#0075ca" },
      { name: "enhancement", color: "#a2eeef" },
    ],
    // A person is addressed by the numeric member id: the id is that number as text, the name is GitLab's `name` when it has one.
    assignees: [
      { login: "ada", name: "Ada Lovelace", id: "11" },
      { login: "grace", name: null, id: "12" },
      { login: "linus", name: "Linus T", id: "13" },
    ],
    truncated: false,
  });
  expect(since(from).map((request) => `${line(request)} ${JSON.stringify(request.query)}`)).toEqual([
    'GET /labels {"per_page":"100","page":"1"}',
    'GET /members/all {"per_page":"100","page":"1"}',
  ]);
});

test("a candidates read for a scope outside the connection is refused and nothing is sent", async () => {
  const from = gitlab.requests.length;
  const message = await failure("GET", `/api/issues/candidates?tracker=gitlab&scope=${encodeURIComponent("other/place")}`);
  expect(message).toContain("400");
  expect(message).toContain("That scope is not part of this connection.");
  expect(since(from)).toHaveLength(0);
});

test("update writes the present fields in one PUT: labels as one comma-joined value, assignees as numeric ids, then reads the issue back", async () => {
  const from = gitlab.requests.length;
  const detail = await update({ title: "Retry the queue on restart", body: "Edited body.", labels: ["docs", "enhancement"], assignees: ["12"] });
  // The answer is the issue read back, so it carries the states and the comments (a system note is not one) a detail does.
  expect(detail).toMatchObject({ tracker: "gitlab", scope: SCOPE, key: "1", title: "Retry the queue on restart", body: "Edited body." });
  expect(detail.labels).toEqual([{ name: "docs" }, { name: "enhancement" }]);
  expect(detail.assignees).toEqual([{ login: "grace" }]);
  expect(detail.states?.map((state) => state.name)).toEqual(["Open", "Closed"]);
  expect(detail.comments.map((comment) => comment.body)).toEqual(["Seen on staging."]);

  const made = since(from);
  // The stored issue is read first (the body, labels and assignees are whole sets), then the one write, then the read back.
  expect(made.map(line)).toEqual(["GET /issues/1", "PUT /issues/1", "GET /issues/1", "GET /issues/1/notes", "GET /issues/1/resource_state_events"]);
  expect(made[1]?.body).toEqual({ title: "Retry the queue on restart", description: "Edited body.", labels: "docs,enhancement", assignee_ids: [12] });
  expect(made.every((request) => request.authorized)).toBe(true);

  // What the stand-in stores is what the service then reads.
  expect(gitlab.issue(1)).toMatchObject({ title: "Retry the queue on restart", description: "Edited body.", labels: ["docs", "enhancement"], assignees: [12], state: "opened" });
  const read = await service.api<Detail>("GET", `/api/issues/item?${qs}&key=1`);
  expect(read).toMatchObject({ title: "Retry the queue on restart", body: "Edited body." });
  expect(read.assignees).toEqual([{ login: "grace" }]);
});

test("an empty assignee list clears them, and a title alone reads nothing first and sends no other field", async () => {
  let from = gitlab.requests.length;
  const cleared = await update({ assignees: [] });
  expect(cleared.assignees).toEqual([]);
  expect(since(from).map(line)).toEqual(["GET /issues/1", "PUT /issues/1", "GET /issues/1", "GET /issues/1/notes", "GET /issues/1/resource_state_events"]);
  expect(since(from)[1]?.body).toEqual({ assignee_ids: [] });
  expect(gitlab.issue(1)?.assignees).toEqual([]);

  from = gitlab.requests.length;
  await update({ title: "Retry the queue" });
  expect(since(from).map(line)).toEqual(["PUT /issues/1", "GET /issues/1", "GET /issues/1/notes", "GET /issues/1/resource_state_events"]);
  expect(since(from)[0]?.body).toEqual({ title: "Retry the queue" });
  expect(gitlab.issue(1)?.labels).toEqual(["docs", "enhancement"]);
});

test("an update with nothing to change, a comma in a label, a non-numeric assignee or a description at the cut is refused before anything is sent", async () => {
  const from = gitlab.requests.length;
  const nothing = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "1" });
  expect(nothing).toContain("400");
  expect(nothing).toContain("Nothing to change");
  // GitLab reads a label as a comma-separated list, so a comma would become two labels.
  const comma = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "1", labels: ["a,b"] });
  expect(comma).toContain("400");
  expect(comma).toContain("A GitLab label cannot contain a comma.");
  // An assignee is the numeric id a candidate carries, never a login typed by hand.
  const login = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "1", assignees: ["ada"] });
  expect(login).toContain("400");
  expect(login).toContain("A GitLab assignee is a numeric candidate id.");
  // A description within 4 bytes of 64 KiB may be the cut form of a longer one, so it is not written.
  const near = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "1", body: "x".repeat(64 * 1024 - 2) });
  expect(near).toContain("400");
  expect(near).toContain("A GitLab description of about 64 KiB cannot be written");
  expect(since(from)).toHaveLength(0);
  expect(gitlab.issue(1)?.labels).toEqual(["docs", "enhancement"]);
});

test("state closes and reopens with one PUT of state_event each, and GitLab stores no close reason", async () => {
  let from = gitlab.requests.length;
  const closed = await setState("Closed");
  expect(closed.state).toEqual({ category: "closed", name: "Closed", close_reason: null });
  expect(writes(from).map((request) => [line(request), request.body])).toEqual([["PUT /issues/1", { state_event: "close" }]]);
  expect(gitlab.issue(1)?.state).toBe("closed");
  expect((await service.api<Detail>("GET", `/api/issues/item?${qs}&key=1`)).state.category).toBe("closed");

  from = gitlab.requests.length;
  const reopened = await setState("Open");
  expect(reopened.state).toEqual({ category: "open", name: "Open", close_reason: null });
  expect(writes(from).map((request) => [line(request), request.body])).toEqual([["PUT /issues/1", { state_event: "reopen" }]]);
  expect(gitlab.issue(1)?.state).toBe("opened");
});

test("a close reason the person sends is not stored, and a state the issue does not offer, or a reason on an open one, sends nothing", async () => {
  let from = gitlab.requests.length;
  const closed = await setState("Closed", "not_planned");
  expect(closed.state).toMatchObject({ category: "closed", name: "Closed", close_reason: null });
  // The reason is dropped before the request: GitLab is sent the state event alone.
  expect(writes(from).map((request) => request.body)).toEqual([{ state_event: "close" }]);
  await setState("Open");

  from = gitlab.requests.length;
  const unknown = await failure("POST", "/api/issues/item/state", { tracker: "gitlab", scope: SCOPE, key: "1", state: "Done" });
  expect(unknown).toContain("400");
  expect(unknown).toContain("That state is not one this issue offers.");
  const reason = await failure("POST", "/api/issues/item/state", { tracker: "gitlab", scope: SCOPE, key: "1", state: "Open", close_reason: "completed" });
  expect(reason).toContain("400");
  expect(reason).toContain("A close reason is only for a closed state.");
  expect(writes(from)).toEqual([]);
  expect(gitlab.issue(1)?.state).toBe("opened");
});

test("a cut read refuses a write that would replace the set it cut, with nothing written", async () => {
  // The stand-in holds issue 3 with a description past 64 KiB: every copy the app can show is the cut form.
  const shown = await service.api<Detail>("GET", `/api/issues/item?${qs}&key=3`);
  expect(new TextEncoder().encode(shown.body).length).toBeLessThanOrEqual(64 * 1024);
  expect(shown.body.length).toBeLessThan(longBody.description.length);
  expect(gitlab.issue(3)?.description).toHaveLength(longBody.description.length);

  let from = gitlab.requests.length;
  const body = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "3", body: "A short replacement." });
  expect(body).toContain("400");
  expect(body).toContain(CUT_DESCRIPTION);
  // It read the stored issue to know, and wrote nothing.
  expect(since(from).map(line)).toEqual(["GET /issues/3"]);
  expect(gitlab.issue(3)?.description).toHaveLength(longBody.description.length);

  // Issue 4 carries 101 labels, one past what a read keeps: replacing the label set is refused the same way.
  from = gitlab.requests.length;
  const labels = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "4", labels: ["bug"] });
  expect(labels).toContain("400");
  expect(labels).toContain(CUT_LABELS);
  expect(since(from).map(line)).toEqual(["GET /issues/4"]);
  expect(gitlab.issue(4)?.labels).toHaveLength(101);

  // Issue 5 carries 51 assignees, one past the 50 a read keeps.
  from = gitlab.requests.length;
  const assignees = await failure("POST", "/api/issues/item/update", { tracker: "gitlab", scope: SCOPE, key: "5", assignees: ["11"] });
  expect(assignees).toContain("400");
  expect(assignees).toContain(CUT_ASSIGNEES);
  expect(since(from).map(line)).toEqual(["GET /issues/5"]);
  expect(gitlab.issue(5)?.assignees).toHaveLength(51);

  // A title alone replaces none of those sets, so it is written.
  from = gitlab.requests.length;
  await update({ title: "Still editable" }, "3");
  expect(writes(from).map((request) => request.body)).toEqual([{ title: "Still editable" }]);
});

test("the stand-in answered every request it was sent, and the token is in none of them", async () => {
  expect(gitlab.requests.length).toBeGreaterThan(0);
  expect(gitlab.requests.every((request) => request.authorized)).toBe(true);
  expect(gitlab.requests.filter((request) => request.status === 404)).toEqual([]);
  expect(JSON.stringify(gitlab.requests)).not.toContain(gitlab.token);
});
