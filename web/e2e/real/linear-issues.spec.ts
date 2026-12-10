import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { LINEAR_STANDIN_TOKEN, startLinearStandIn, type LinearStandIn } from "./tracker-standin";

// One stand-in and one connection are shared, and each test builds on what the one before wrote.
test.describe.configure({ mode: "serial" });

/**
 * R15 (Linear): the issue update, state, candidates and the refusal on a cut read, through a real `orbynd` with `ORBYN_ISSUES=1`
 * and the Linear stand-in (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_LINEAR`. The API key goes into
 * the in-memory credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`), never the keychain, and the stand-in never records it. The
 * connection is made through the real connect route; every assertion goes through the service routes and then the stand-in's own
 * recorded GraphQL operations and state.
 *
 * "Cut read" is docs/issues.md "As built, Linear": the read cuts a description at 64 KiB, so a body write on an issue whose
 * stored description is longer is `400 invalid` and nothing is written (the stored issue is read first), and a body of about
 * 64 KiB is refused before any request; an issue with more labels than one read (the stand-in's `moreLabels`) refuses a label write.
 */

const SCOPE = "ENG";
const ENG_CY = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

let service: Service;
let linear: LinearStandIn;

const operations = () => linear.requests.map((request) => request.operation);
const updates = () => linear.requests.filter((request) => request.operation === "OrbynIssueUpdate");

async function failure(method: string, path: string, body?: unknown): Promise<string> {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
}

test.beforeAll(async () => {
  linear = await startLinearStandIn();
  // One issue whose stored description is past the 64 KiB one read returns.
  linear.state.issues.push({
    id: "55555555-5555-4555-8555-555555555555",
    key: "ENG-5",
    title: "A very long description",
    body: "a".repeat(70_000),
    state: "Todo",
    labels: ["bug"],
    assignee: null,
    author: linear.state.viewerId,
    createdAt: "2026-11-10T00:00:00Z",
    updatedAt: "2026-11-10T00:00:00Z",
    comments: [],
  });
  // One issue the read reports more labels for than it returned (a next page of labels).
  linear.state.issues.push({
    id: "66666666-6666-4666-8666-666666666666",
    key: "ENG-6",
    title: "Labelled beyond one read",
    body: "Short.",
    state: "Todo",
    labels: ["bug"],
    moreLabels: true,
    assignee: null,
    author: linear.state.viewerId,
    createdAt: "2026-11-10T00:00:00Z",
    updatedAt: "2026-11-10T00:00:00Z",
    comments: [],
  });
  ({ service } = await startProject({
    issues: true,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));
});
test.afterAll(async () => {
  await service?.stop();
  await linear?.stop();
});

test("the real connect route stores the connection and never echoes the token", async () => {
  const connected = await service.api<{ tracker: string; connected: boolean; scope?: string | null }>(
    "POST",
    "/api/issues/trackers/linear/connect",
    { scope: SCOPE, token: LINEAR_STANDIN_TOKEN },
  );
  expect(connected).toMatchObject({ tracker: "linear", connected: true, scope: SCOPE });
  expect(JSON.stringify(connected)).not.toContain(LINEAR_STANDIN_TOKEN);
  const rows = await service.api<{ tracker: string; connected: boolean }[]>("GET", "/api/issues/trackers");
  expect(rows.find((row) => row.tracker === "linear")?.connected).toBe(true);
});

test("candidates are the team's labels with their colour and its members with the user id a write takes", async () => {
  const candidates = await service.api<{
    labels: { name: string; color?: string | null }[];
    assignees: { login: string; name?: string | null; id: string }[];
    truncated: boolean;
  }>("GET", `/api/issues/candidates?tracker=linear&scope=${SCOPE}`);
  expect(candidates.labels.map((label) => label.name)).toEqual(["bug", "ui", "docs", "shared"]);
  expect(candidates.labels.find((label) => label.name === "bug")?.color).toBeTruthy();
  expect(candidates.assignees.map((person) => person.id)).toEqual([
    "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
    "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
    ENG_CY,
  ]);
  expect(candidates.assignees.map((person) => person.login)).toEqual(["Ann", "Bo", "Cy"]);
  expect(candidates.truncated).toBe(false);
  expect(operations()).toEqual(expect.arrayContaining(["OrbynTeamLabels", "OrbynTeamMembers"]));
  expect(linear.requests.every((request) => request.authorized)).toBe(true);
  expect(JSON.stringify(linear.requests)).not.toContain(LINEAR_STANDIN_TOKEN);
});

test("an update is one issueUpdate mutation and answers the issue read back", async () => {
  const before = updates().length;
  const updated = await service.api<{
    tracker: string;
    scope: string;
    key: string;
    title: string;
    body: string;
    labels: { name: string }[];
    assignees: { login: string }[];
  }>("POST", "/api/issues/item/update", {
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-2",
    title: "Add dark mode (system theme)",
    body: "Follow the system theme on the settings page.",
    labels: ["ui", "docs"],
    assignees: [ENG_CY],
  });
  expect(updated).toMatchObject({
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-2",
    title: "Add dark mode (system theme)",
    body: "Follow the system theme on the settings page.",
  });
  expect(updated.labels.map((label) => label.name)).toEqual(["ui", "docs"]);
  expect(updated.assignees).toHaveLength(1);

  // The tracker holds it, and took exactly one mutation, preceded by the label lookup and the stored-issue read.
  expect(linear.state.issues.find((issue) => issue.key === "ENG-2")).toMatchObject({
    title: "Add dark mode (system theme)",
    body: "Follow the system theme on the settings page.",
    labels: ["ui", "docs"],
    assignee: ENG_CY,
  });
  expect(updates()).toHaveLength(before + 1);
  expect(updates().at(-1)).toMatchObject({ method: "POST", path: "/graphql", authorized: true });
  expect(operations()).toEqual(expect.arrayContaining(["OrbynIssueRef", "OrbynLabels", "OrbynIssueStored"]));

  // Only the fields present are written: a title-only update leaves the rest as it was.
  const titleOnly = await service.api<{ title: string; body: string; labels: { name: string }[] }>("POST", "/api/issues/item/update", {
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-2",
    title: "Add dark mode",
  });
  expect(titleOnly.title).toBe("Add dark mode");
  expect(titleOnly.body).toBe("Follow the system theme on the settings page.");
  expect(titleOnly.labels.map((label) => label.name)).toEqual(["ui", "docs"]);

  // An empty assignee set clears the one assignee.
  const cleared = await service.api<{ assignees: unknown[] }>("POST", "/api/issues/item/update", {
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-2",
    assignees: [],
  });
  expect(cleared.assignees).toEqual([]);
  expect(linear.state.issues.find((issue) => issue.key === "ENG-2")?.assignee).toBeNull();
});

test("a refused update changes nothing and sends no mutation", async () => {
  const before = updates().length;
  // Nothing to change is the route's own 400.
  expect(await failure("POST", "/api/issues/item/update", { tracker: "linear", scope: SCOPE, key: "ENG-2" })).toContain("400");
  // A label the workspace lacks is 400 invalid with no mutation.
  const unknown = await failure("POST", "/api/issues/item/update", { tracker: "linear", scope: SCOPE, key: "ENG-2", labels: ["no-such-label"] });
  expect(unknown).toContain("400");
  // A scope outside the connection is refused as everywhere else.
  expect(await failure("POST", "/api/issues/item/update", { tracker: "linear", scope: "OPS", key: "OPS-1", title: "Elsewhere" })).toContain("400");
  expect(updates()).toHaveLength(before);
});

test("a state write moves the issue through the team's own workflow states", async () => {
  const detail = await service.api<{ states?: { name: string; category: string }[] | null }>("GET", `/api/issues/item?tracker=linear&scope=${SCOPE}&key=ENG-1`);
  expect(detail.states?.map((state) => [state.name, state.category])).toEqual([
    ["Triage", "open"],
    ["Backlog", "open"],
    ["Todo", "open"],
    ["In Progress", "open"],
    ["In Review", "open"],
    ["Done", "closed"],
    ["Canceled", "closed"],
    ["Duplicate", "closed"],
  ]);

  const before = updates().length;
  const closed = await service.api<{ state: { category: string; name: string; close_reason?: string | null } }>("POST", "/api/issues/item/state", {
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-1",
    state: "Done",
    close_reason: "not_planned",
  });
  // Linear keeps no close reason apart from the state type, so none comes back whatever was sent.
  expect(closed.state).toMatchObject({ category: "closed", name: "Done" });
  expect(closed.state.close_reason ?? null).toBeNull();
  expect(linear.state.issues.find((issue) => issue.key === "ENG-1")?.state).toBe("Done");
  expect(updates()).toHaveLength(before + 1);

  const reopened = await service.api<{ state: { category: string; name: string } }>("POST", "/api/issues/item/state", {
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-1",
    state: "In Review",
  });
  expect(reopened.state).toMatchObject({ category: "open", name: "In Review" });
  expect(linear.state.issues.find((issue) => issue.key === "ENG-1")?.state).toBe("In Review");
  expect(updates()).toHaveLength(before + 2);

  // A name the team does not offer is 400 invalid, with nothing written.
  const refused = await failure("POST", "/api/issues/item/state", { tracker: "linear", scope: SCOPE, key: "ENG-1", state: "Shipped" });
  expect(refused).toContain("400");
  expect(updates()).toHaveLength(before + 2);
  expect(linear.state.issues.find((issue) => issue.key === "ENG-1")?.state).toBe("In Review");
});

test("a body of about 64 KiB is refused before the tracker is asked anything", async () => {
  const before = linear.requests.length;
  const refused = await failure("POST", "/api/issues/item/update", { tracker: "linear", scope: SCOPE, key: "ENG-2", body: "b".repeat(65_534) });
  expect(refused).toContain("400");
  expect(refused).toContain("A Linear description of about 64 KiB cannot be written: the read may have cut it. Edit it in Linear.");
  expect(linear.requests).toHaveLength(before);
});

test("a description the read cut refuses a body write, and nothing is written", async () => {
  const before = updates().length;
  const stored = linear.state.issues.find((issue) => issue.key === "ENG-5")?.body;
  const from = linear.requests.length;
  const refused = await failure("POST", "/api/issues/item/update", { tracker: "linear", scope: SCOPE, key: "ENG-5", body: "Short replacement." });
  expect(refused).toContain("400");
  expect(refused).toContain(
    "This Linear description is longer than one read, so Orbyn only has its first 64 KiB: writing it back would drop the rest. Edit it in Linear.",
  );
  // The stored issue was read first; no mutation followed and the description is untouched.
  expect(linear.requests.slice(from).filter((request) => request.operation === "OrbynIssueStored").length).toBeGreaterThan(0);
  expect(updates()).toHaveLength(before);
  expect(linear.state.issues.find((issue) => issue.key === "ENG-5")?.body).toBe(stored);
  // A title-only write needs no read of the description, so it is not refused.
  const renamed = await service.api<{ title: string }>("POST", "/api/issues/item/update", {
    tracker: "linear",
    scope: SCOPE,
    key: "ENG-5",
    title: "A very long description (renamed)",
  });
  expect(renamed.title).toBe("A very long description (renamed)");
  expect(updates()).toHaveLength(before + 1);
});

test("an issue with more labels than one read refuses a label write, and nothing is written", async () => {
  const before = updates().length;
  const refused = await failure("POST", "/api/issues/item/update", { tracker: "linear", scope: SCOPE, key: "ENG-6", labels: ["ui"] });
  expect(refused).toContain("400");
  expect(refused).toContain(
    "This Linear issue has more labels than one read, so Orbyn only has the first 100: writing the set back would drop the rest. Change them in Linear.",
  );
  expect(updates()).toHaveLength(before);
  expect(linear.state.issues.find((issue) => issue.key === "ENG-6")?.labels).toEqual(["bug"]);
});
