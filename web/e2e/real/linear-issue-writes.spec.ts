import { randomUUID } from "node:crypto";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import {
  LINEAR_STANDIN_TOKEN,
  startLinearStandIn,
  type LinearIssueFixture,
  type LinearStandIn,
  type RecordedRequest,
} from "./tracker-standin";

/**
 * R15 (Linear): create, comment and react through a real `orbynd` with `ORBYN_ISSUES=1` and the Linear stand-in
 * (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_LINEAR`.
 *
 * Real: the service process, its HTTP routes (`POST /api/issues/item/create`, `/comment`, `/react` and the issue read),
 * the contract checks, the Linear client's GraphQL documents and the service's own answer shapes. The connection is made
 * through the real connect route; the API key goes into the in-memory credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`),
 * never the keychain, and the stand-in never records it. No browser: every call is `service.api` on loopback.
 *
 * Stand-in: Linear itself. It answers the fixed documents the client sends (`OrbynTeamId`, `OrbynLabels`,
 * `OrbynIssueCreate`, `OrbynIssueRef`, `OrbynCommentCreate`, `OrbynCommentRef`, the reaction reads, `OrbynReactionCreate`,
 * `OrbynReactionDelete`, `OrbynViewer`) from a fixture and records each operation with the GraphQL variables as sent.
 *
 * Covered: the exact variables of one create (title trimmed, description, label ids, assignee id), the answer, the stored
 * issue and a later read; every create refusal the service makes before it asks Linear anything (blank, over-long and
 * multi-line title, oversized body, bad or too many labels, bad or too many assignees, scope outside the connection) and
 * the two it makes after a lookup (a label or template Linear does not have), none of which sends the create mutation; one
 * `commentCreate` and the issue read listing it, with a blank, an oversized and an unknown-issue comment sending no write;
 * reactions on the issue and on a comment: add, add again (the client sends the mutation again and Linear stays idempotent),
 * remove (only the signed-in account's own reaction is deleted) and remove again (no delete is sent).
 *
 * Not covered: Linear's own refusals (an assignee id it does not know, a label from another team, rate limits and auth
 * failures, which the stand-in does not model for writes), a template-filled body, the "possibly created" answer after a
 * cut connection, the web UI, and the real api.linear.app.
 */

const SCOPE = "ENG";
const ENG_TEAM_ID = "team-eng";
const ENG_CY = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const VIEWER = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const THUMBS_UP = "👍";
const HOORAY = "🎉";

interface IssueAnswer {
  tracker: string;
  scope: string;
  key: string;
  title: string;
  body: string;
  state: { category: string; name: string };
  labels: { name: string }[];
  assignees: { login: string }[];
  comments: { id: string; body: string; author?: { login: string } | null; created_at: string }[];
  reactions?: { content: string; count: number }[] | null;
}

interface CommentAnswer {
  id: string;
  body: string;
  author?: { login: string } | null;
  created_at: string;
}

let service: Service;
let linear: LinearStandIn;
let counter = 0;

const unique = (label: string) => `${label} ${Date.now().toString(36)}-${++counter}`;
/** The recorded requests after `from`, in order. */
const since = (from: number): RecordedRequest[] => linear.requests.slice(from);
const operationsSince = (from: number) => since(from).map((request) => request.operation);
const withOperation = (from: number, operation: string) => since(from).filter((request) => request.operation === operation);

async function failure(method: string, path: string, body?: unknown): Promise<string> {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
}

const itemPath = (key: string) => `/api/issues/item?tracker=linear&scope=${SCOPE}&key=${key}`;

/** One fresh issue in the stand-in, numbered the way a create would number it, so no test depends on another's issues. */
function seedIssue(options: { comments?: LinearIssueFixture["comments"]; reactions?: LinearIssueFixture["reactions"] } = {}): LinearIssueFixture {
  const next = linear.state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
  const issue: LinearIssueFixture = {
    id: randomUUID(),
    key: `${SCOPE}-${next}`,
    title: unique("Seeded"),
    body: "Seeded for a write test.",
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
test.afterAll(async () => {
  await service?.stop();
  await linear?.stop();
});

test.describe("create", () => {
  const attribution = "Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";

  test("one issueCreate carries the trimmed title, description, label ids and assignee, and the issue reads back", async () => {
    const title = unique("Create everything");
    const from = linear.requests.length;
    const count = linear.state.issues.length;
    const created = await service.api<IssueAnswer>("POST", "/api/issues/item/create", {
      tracker: "linear",
      scope: SCOPE,
      title: `  ${title}  `,
      body: "Describe it.\n\nWith a second paragraph.",
      labels: ["ui", "docs"],
      assignees: [ENG_CY],
    });

    // The lookups the write needs, then exactly one mutation, with the variables as the person's text only.
    expect(operationsSince(from)).toEqual(["OrbynTeamId", "OrbynLabels", "OrbynIssueCreate"]);
    const mutations = withOperation(from, "OrbynIssueCreate");
    expect(mutations).toHaveLength(1);
    expect(mutations[0]).toMatchObject({ method: "POST", path: "/graphql", authorized: true });
    expect(mutations[0]?.variables).toEqual({
      input: {
        teamId: ENG_TEAM_ID,
        title,
        description: "Describe it.\n\nWith a second paragraph.\n\n" + attribution,
        labelIds: ["label-ui", "label-docs"],
        assigneeId: ENG_CY,
      },
    });
    expect(since(from).every((request) => request.authorized)).toBe(true);
    expect(JSON.stringify(since(from))).not.toContain(LINEAR_STANDIN_TOKEN);

    // The answer is the created issue as Linear stored it.
    expect(created).toMatchObject({
      tracker: "linear",
      scope: SCOPE,
      title,
      body: "Describe it.\n\nWith a second paragraph.\n\n" + attribution,
      comments: [],
    });
    expect(created.key).toMatch(/^ENG-\d+$/);
    expect(created.state.category).toBe("open");
    expect(created.labels.map((label) => label.name)).toEqual(["ui", "docs"]);
    expect(created.assignees.map((person) => person.login.toLowerCase())).toEqual(["cy"]);

    // The tracker holds exactly one more issue, and a separate read returns the same one.
    expect(linear.state.issues).toHaveLength(count + 1);
    expect(stored(created.key)).toMatchObject({ title, labels: ["ui", "docs"], assignee: ENG_CY });
    const read = await service.api<IssueAnswer>("GET", itemPath(created.key));
    expect(read).toMatchObject({ key: created.key, title, body: created.body });
    expect(read.labels.map((label) => label.name)).toEqual(["ui", "docs"]);
    expect(read.assignees.map((person) => person.login.toLowerCase())).toEqual(["cy"]);
  });

  test("a title alone sends no label lookup and no assignee", async () => {
    const title = unique("Create title only");
    const from = linear.requests.length;
    const created = await service.api<IssueAnswer>("POST", "/api/issues/item/create", { tracker: "linear", scope: SCOPE, title });
    expect(operationsSince(from)).toEqual(["OrbynTeamId", "OrbynIssueCreate"]);
    expect(withOperation(from, "OrbynIssueCreate")[0]?.variables).toEqual({
      input: { teamId: ENG_TEAM_ID, title, description: attribution, labelIds: [] },
    });
    expect(created).toMatchObject({ title, body: attribution, labels: [], assignees: [] });
    expect(stored(created.key)?.assignee ?? null).toBeNull();
  });

  const refusals: { name: string; body: Record<string, unknown>; message: string }[] = [
    { name: "a blank title", body: { title: "   " }, message: "The issue needs a title." },
    { name: "a title over 256 characters", body: { title: "t".repeat(257) }, message: "The title is over 256 characters." },
    { name: "a title with a line break", body: { title: "one\ntwo" }, message: "A title is one line." },
    { name: "a body over 64 KiB", body: { title: "Fine", body: "b".repeat(65_537) }, message: "The issue body is over 64 KiB." },
    { name: "more than 50 labels", body: { title: "Fine", labels: Array.from({ length: 51 }, (_, index) => `l${index}`) }, message: "You can set at most 50 labels." },
    { name: "an empty label name", body: { title: "Fine", labels: [""] }, message: "A label name is empty, too long or has control characters." },
    { name: "a label name over 200 characters", body: { title: "Fine", labels: ["x".repeat(201)] }, message: "A label name is empty, too long or has control characters." },
    { name: "a label name with a control character", body: { title: "Fine", labels: ["bu\ng"] }, message: "A label name is empty, too long or has control characters." },
    { name: "more than 25 assignees", body: { title: "Fine", assignees: Array.from({ length: 26 }, (_, index) => `u${index}`) }, message: "You can assign at most 25 people." },
    { name: "an empty assignee id", body: { title: "Fine", assignees: [""] }, message: "That assignee id is not valid." },
    { name: "two assignees, which Linear's one-assignee issue cannot hold", body: { title: "Fine", assignees: [ENG_CY, VIEWER] }, message: "A Linear issue has one assignee at most." },
    { name: "a scope outside the connection", body: { title: "Fine", scope: "OPS" }, message: "That scope is not part of this connection." },
  ];
  for (const refusal of refusals) {
    test(`${refusal.name} is refused before Linear is asked anything`, async () => {
      const from = linear.requests.length;
      const issues = JSON.stringify(linear.state.issues);
      const message = await failure("POST", "/api/issues/item/create", { tracker: "linear", scope: SCOPE, ...refusal.body });
      expect(message).toContain("400");
      expect(message).toContain(refusal.message);
      expect(linear.requests).toHaveLength(from);
      expect(JSON.stringify(linear.state.issues)).toBe(issues);
    });
  }

  test("a label or template Linear does not have is refused after the lookup, with no create mutation", async () => {
    const issues = JSON.stringify(linear.state.issues);
    const from = linear.requests.length;
    const label = await failure("POST", "/api/issues/item/create", {
      tracker: "linear",
      scope: SCOPE,
      title: unique("Unknown label"),
      labels: ["no-such-label"],
    });
    expect(label).toContain("400");
    expect(label).toContain("Linear has no label by one of the names given.");
    expect(operationsSince(from)).toEqual(["OrbynTeamId", "OrbynLabels"]);

    const mark = linear.requests.length;
    const template = await failure("POST", "/api/issues/item/create", {
      tracker: "linear",
      scope: SCOPE,
      title: unique("Unknown template"),
      template: "no-such-template",
    });
    expect(template).toContain("400");
    expect(template).toContain("Unknown issue template.");
    expect(withOperation(mark, "OrbynIssueCreate")).toHaveLength(0);
    expect(withOperation(from, "OrbynIssueCreate")).toHaveLength(0);
    expect(JSON.stringify(linear.state.issues)).toBe(issues);
  });
});

test.describe("comment", () => {
  test("one commentCreate is sent, the answer is the comment, and the issue read lists it", async () => {
    const issue = seedIssue();
    const body = `${unique("A comment")}\n\n- with a list item`;
    const from = linear.requests.length;
    const answer = await service.api<CommentAnswer>("POST", "/api/issues/item/comment", {
      tracker: "linear",
      scope: SCOPE,
      key: issue.key,
      body,
    });

    expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynCommentCreate"]);
    const mutations = withOperation(from, "OrbynCommentCreate");
    expect(mutations).toHaveLength(1);
    expect(mutations[0]?.variables).toEqual({ input: { issueId: issue.id, body } });
    expect(since(from).every((request) => request.authorized)).toBe(true);

    expect(answer.body).toBe(body);
    expect(answer.id).toBeTruthy();
    expect(answer.author?.login.toLowerCase()).toBe("ann");
    expect(answer.created_at).toBeTruthy();
    expect(stored(issue.key)?.comments.map((comment) => comment.body)).toEqual([body]);

    const read = await service.api<IssueAnswer>("GET", itemPath(issue.key));
    expect(read.comments.map((comment) => [comment.id, comment.body])).toEqual([[answer.id, body]]);
  });

  test("a second comment is a second mutation and the read lists both, oldest first", async () => {
    const issue = seedIssue();
    const first = unique("First");
    const second = unique("Second");
    const one = await service.api<CommentAnswer>("POST", "/api/issues/item/comment", { tracker: "linear", scope: SCOPE, key: issue.key, body: first });
    const from = linear.requests.length;
    const two = await service.api<CommentAnswer>("POST", "/api/issues/item/comment", { tracker: "linear", scope: SCOPE, key: issue.key, body: second });
    expect(withOperation(from, "OrbynCommentCreate")).toHaveLength(1);
    expect(one.id).not.toBe(two.id);
    const read = await service.api<IssueAnswer>("GET", itemPath(issue.key));
    expect(read.comments.map((comment) => comment.body)).toEqual([first, second]);
  });

  const bad: { name: string; body: string; message: string }[] = [
    { name: "a blank comment", body: "  \n\t ", message: "The comment is empty." },
    { name: "an empty comment", body: "", message: "The comment is empty." },
    { name: "a comment over 64 KiB", body: "c".repeat(65_537), message: "The comment is over 64 KiB." },
  ];
  for (const refusal of bad) {
    test(`${refusal.name} is refused before Linear is asked anything`, async () => {
      const issue = seedIssue();
      const from = linear.requests.length;
      const message = await failure("POST", "/api/issues/item/comment", { tracker: "linear", scope: SCOPE, key: issue.key, body: refusal.body });
      expect(message).toContain("400");
      expect(message).toContain(refusal.message);
      expect(linear.requests).toHaveLength(from);
      expect(stored(issue.key)?.comments).toEqual([]);
    });
  }

  test("a key that is not an issue identifier, or a scope outside the connection, sends nothing", async () => {
    const issue = seedIssue();
    const from = linear.requests.length;
    expect(await failure("POST", "/api/issues/item/comment", { tracker: "linear", scope: SCOPE, key: "not a key", body: "Hello" })).toContain("400");
    expect(await failure("POST", "/api/issues/item/comment", { tracker: "linear", scope: "OPS", key: "OPS-1", body: "Hello" })).toContain("400");
    expect(linear.requests).toHaveLength(from);
    expect(stored(issue.key)?.comments).toEqual([]);
  });

  test("an issue Linear does not have is 404 after the lookup, and no comment is written", async () => {
    const issue = seedIssue();
    const from = linear.requests.length;
    const message = await failure("POST", "/api/issues/item/comment", { tracker: "linear", scope: SCOPE, key: "ENG-99999", body: "Hello" });
    expect(message).toContain("404");
    expect(operationsSince(from)).toEqual(["OrbynIssueRef"]);
    expect(withOperation(from, "OrbynCommentCreate")).toHaveLength(0);
    expect(stored(issue.key)?.comments).toEqual([]);
  });
});

test.describe("react", () => {
  const reactOn = (key: string, on: boolean, extra: Record<string, unknown> = {}, reaction = "thumbs_up") =>
    service.api<IssueAnswer>("POST", "/api/issues/item/react", { tracker: "linear", scope: SCOPE, key, reaction, on, ...extra });

  test("on the issue: add, add again, remove and remove again, and only the account's own reaction is touched", async () => {
    // Cy has already reacted with the same emoji; that one must survive every step.
    const issue = seedIssue({ reactions: [{ id: `r-${randomUUID()}`, emoji: THUMBS_UP, userId: ENG_CY }] });

    let from = linear.requests.length;
    const added = await reactOn(issue.key, true);
    expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynReactionCreate", "OrbynIssue", "OrbynIssueHistory", "OrbynIssueReactions"]);
    expect(withOperation(from, "OrbynReactionCreate")[0]?.variables).toEqual({ input: { issueId: issue.id, emoji: THUMBS_UP } });
    expect(added.key).toBe(issue.key);
    expect(added.reactions).toEqual([{ content: THUMBS_UP, count: 2 }]);
    expect(stored(issue.key)?.reactions?.filter((row) => row.userId === VIEWER)).toHaveLength(1);

    // Adding again sends the mutation again (Linear is idempotent) and the answer and the stored rows do not change.
    from = linear.requests.length;
    const again = await reactOn(issue.key, true);
    expect(withOperation(from, "OrbynReactionCreate")).toHaveLength(1);
    expect(again.reactions).toEqual([{ content: THUMBS_UP, count: 2 }]);
    expect(stored(issue.key)?.reactions).toHaveLength(2);

    // Removing deletes the account's own reaction by its id: the lookup, the viewer, then one delete.
    const own = stored(issue.key)?.reactions?.find((row) => row.userId === VIEWER);
    from = linear.requests.length;
    const removed = await reactOn(issue.key, false);
    expect(operationsSince(from)).toEqual([
      "OrbynIssueRef",
      "OrbynIssueReactions",
      "OrbynViewer",
      "OrbynReactionDelete",
      "OrbynIssue",
      "OrbynIssueHistory",
      "OrbynIssueReactions",
    ]);
    expect(withOperation(from, "OrbynReactionDelete")[0]?.variables).toEqual({ id: own?.id });
    expect(removed.reactions).toEqual([{ content: THUMBS_UP, count: 1 }]);
    expect(stored(issue.key)?.reactions?.map((row) => row.userId)).toEqual([ENG_CY]);

    // Removing again finds nothing of the account's own, so no delete is sent and the answer is unchanged.
    from = linear.requests.length;
    const removedAgain = await reactOn(issue.key, false);
    expect(withOperation(from, "OrbynReactionDelete")).toHaveLength(0);
    expect(withOperation(from, "OrbynReactionCreate")).toHaveLength(0);
    expect(removedAgain.reactions).toEqual([{ content: THUMBS_UP, count: 1 }]);
    expect(stored(issue.key)?.reactions?.map((row) => row.userId)).toEqual([ENG_CY]);
  });

  test("a second emoji is counted on its own, and the answer is the issue read back", async () => {
    const issue = seedIssue();
    await reactOn(issue.key, true);
    const both = await reactOn(issue.key, true, {}, "hooray");
    expect(both.reactions).toEqual([
      { content: THUMBS_UP, count: 1 },
      { content: HOORAY, count: 1 },
    ]);
    expect(both).toMatchObject({ key: issue.key, title: issue.title });
    expect(stored(issue.key)?.reactions?.map((row) => row.emoji)).toEqual([THUMBS_UP, HOORAY]);
  });

  test("on a comment: add, add again, remove and remove again, leaving the issue's own reactions alone", async () => {
    const commentId = `c-${randomUUID()}`;
    const issue = seedIssue({
      comments: [{ id: commentId, body: unique("Reactable"), author: VIEWER, createdAt: "2026-11-11T00:00:00Z" }],
      reactions: [{ id: `r-${randomUUID()}`, emoji: HOORAY, userId: ENG_CY }],
    });
    const rows = () => stored(issue.key)?.comments.find((comment) => comment.id === commentId)?.reactions ?? [];

    let from = linear.requests.length;
    const added = await reactOn(issue.key, true, { comment_id: commentId });
    expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynCommentRef", "OrbynReactionCreate", "OrbynIssue", "OrbynIssueHistory", "OrbynIssueReactions"]);
    expect(withOperation(from, "OrbynReactionCreate")[0]?.variables).toEqual({ input: { commentId, emoji: THUMBS_UP } });
    expect(rows().map((row) => [row.emoji, row.userId])).toEqual([[THUMBS_UP, VIEWER]]);
    // The answer's counts are the issue's, which a comment reaction does not change.
    expect(added.reactions).toEqual([{ content: HOORAY, count: 1 }]);
    expect(stored(issue.key)?.reactions).toHaveLength(1);

    from = linear.requests.length;
    await reactOn(issue.key, true, { comment_id: commentId });
    expect(withOperation(from, "OrbynReactionCreate")).toHaveLength(1);
    expect(rows()).toHaveLength(1);

    const own = rows()[0];
    from = linear.requests.length;
    await reactOn(issue.key, false, { comment_id: commentId });
    expect(operationsSince(from)).toEqual([
      "OrbynIssueRef",
      "OrbynCommentRef",
      "OrbynCommentReactions",
      "OrbynViewer",
      "OrbynReactionDelete",
      "OrbynIssue",
      "OrbynIssueHistory",
      "OrbynIssueReactions",
    ]);
    expect(withOperation(from, "OrbynReactionDelete")[0]?.variables).toEqual({ id: own?.id });
    expect(rows()).toEqual([]);

    from = linear.requests.length;
    await reactOn(issue.key, false, { comment_id: commentId });
    expect(withOperation(from, "OrbynReactionDelete")).toHaveLength(0);
    expect(rows()).toEqual([]);
    expect(stored(issue.key)?.reactions).toHaveLength(1);
  });

  test("a comment of another issue is refused after the lookup, and no reaction is written", async () => {
    const foreign = `c-${randomUUID()}`;
    seedIssue({ comments: [{ id: foreign, body: unique("Elsewhere"), author: VIEWER, createdAt: "2026-11-11T00:00:00Z" }] });
    const issue = seedIssue();
    const before = JSON.stringify(linear.state.issues);
    const from = linear.requests.length;
    const message = await failure("POST", "/api/issues/item/react", {
      tracker: "linear",
      scope: SCOPE,
      key: issue.key,
      comment_id: foreign,
      reaction: "thumbs_up",
      on: true,
    });
    expect(message).toContain("404");
    expect(operationsSince(from)).toEqual(["OrbynIssueRef", "OrbynCommentRef"]);
    expect(JSON.stringify(linear.state.issues)).toBe(before);
  });

  test("an unknown issue is 404 after the lookup, and a malformed request sends nothing", async () => {
    const issue = seedIssue();
    const before = JSON.stringify(linear.state.issues);
    let from = linear.requests.length;
    const missing = await failure("POST", "/api/issues/item/react", { tracker: "linear", scope: SCOPE, key: "ENG-99999", reaction: "heart", on: true });
    expect(missing).toContain("404");
    expect(operationsSince(from)).toEqual(["OrbynIssueRef"]);

    from = linear.requests.length;
    // A reaction the contract does not have is refused by the route's own parsing.
    expect(await failure("POST", "/api/issues/item/react", { tracker: "linear", scope: SCOPE, key: issue.key, reaction: "shrug", on: true })).toMatch(/: 4\d\d /);
    // A comment id with a control character is refused by the service before any request.
    expect(
      await failure("POST", "/api/issues/item/react", { tracker: "linear", scope: SCOPE, key: issue.key, comment_id: "c\n1", reaction: "heart", on: true }),
    ).toContain("400");
    // A scope outside the connection is refused as everywhere else.
    expect(await failure("POST", "/api/issues/item/react", { tracker: "linear", scope: "OPS", key: "OPS-1", reaction: "heart", on: true })).toContain("400");
    expect(linear.requests).toHaveLength(from);
    expect(JSON.stringify(linear.state.issues)).toBe(before);
  });
});
