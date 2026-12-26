import { isAzureWiqlRead } from "./service/azureRequests";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { AZURE_STANDIN_TOKEN, startAzureStandIn, type AzureStandIn } from "./tracker-standin";

/**
 * R15 (Azure DevOps): create, comment and react through a real `orbynd` with `ORBYN_ISSUES=1` and the Azure DevOps
 * stand-in (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_AZURE`. The PAT goes into the
 * in-memory credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`), never the keychain, and the stand-in never records it.
 *
 * Real: the service process, its HTTP routes (`POST /api/issues/item/create`, `/comment`, `/react`, no browser), the
 * connect route, the request validation that runs before anything is sent, and the REST calls `azure.rs` builds (the JSON
 * patch of a create, the comment text, the reaction path and its PUT or DELETE).
 * Stand-in: the Azure DevOps server. It keeps work items, comments and held reactions in memory and records each request and
 * each JSON body it reads, so a test asserts the exact bytes the service sent and what the tracker now holds.
 * Covered: a create with title, description, tag and assignee (patch ops, answer, a read of the new item); the create
 * refusals decided before a send; a comment (one POST, the answer, the item read lists it) and its refusals; a reaction on a
 * comment, both directions and the idempotent repeat, and its refusals.
 * Not covered: a real Azure DevOps server, a template-filled create, a comment whose outcome is unknown ("possibly
 * created"), editing or deleting a comment, and any browser rendering of these writes.
 *
 * Azure DevOps reacts on comments only and has six of the eight reactions, so a reaction on the work item itself, `rocket`
 * and `eyes` are refused by the service (`400 invalid`) with nothing sent.
 *
 * Every test makes its own work item and compares against state it captured itself, so none depends on another having run.
 */

const ATTRIBUTION = "Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";
const SCOPE = "acme/Orbyn";
const TOKEN_LEAK = AZURE_STANDIN_TOKEN;
const WORK_ITEMS = "/acme/Orbyn/_apis/wit/workitems";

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
  body: string;
  state: { category: string; name: string };
  labels: { name: string }[];
  assignees: { login: string }[];
  comment_count: number;
  comments: Comment[];
  reactions?: { content: string; count: number }[] | null;
  states?: { name: string; category: string }[] | null;
}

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
  expect(JSON.stringify(connected)).not.toContain(TOKEN_LEAK);
});
test.afterAll(async () => {
  await service?.stop();
  await azure?.stop();
});

async function failure(method: string, path: string, body?: unknown): Promise<string> {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
}

const createItem = (input: Record<string, unknown>) =>
  service.api<Detail>("POST", "/api/issues/item/create", { tracker: "azure_devops", scope: SCOPE, ...input });
const comment = (key: string, body: string) =>
  service.api<Comment>("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key, body });
const react = (key: string, commentId: string | undefined, reaction: string, on: boolean) =>
  service.api<Detail>("POST", "/api/issues/item/react", {
    tracker: "azure_devops",
    scope: SCOPE,
    key,
    ...(commentId === undefined ? {} : { comment_id: commentId }),
    reaction,
    on,
  });
const readItem = (key: string) =>
  service.api<Detail>("GET", `/api/issues/item?tracker=azure_devops&scope=${encodeURIComponent(SCOPE)}&key=${encodeURIComponent(key)}`);
const held = (key: string) => azure.state.issues.find((issue) => issue.id === Number(key));
const requestsSince = (count: number) => azure.requests.slice(count).filter((request) => !isAzureWiqlRead(SCOPE, request));
const bodiesSince = (count: number) => azure.bodies.slice(count).filter((sent) => !isAzureWiqlRead(SCOPE, sent));

/** A work item of this test's own, made through the service, with no comment on it. */
async function ownItem(title: string): Promise<string> {
  return (await createItem({ title })).key;
}

test("a create sends one JSON patch with the title, description, tag and assignee, and the item reads back", async () => {
  const requestsBefore = azure.requests.length;
  const bodiesBefore = azure.bodies.length;
  const itemsBefore = azure.state.issues.length;

  const created = await createItem({
    // The title is trimmed before it is sent; the description is escaped and its line break becomes <br>.
    title: "  Dark mode for the tray  ",
    body: "Line one & <two>\nLine three",
    labels: ["ui", "docs"],
    assignees: ["bo@example.test"],
  });

  // The one write: a POST to the type the project prefers, as a JSON patch, in the order azure.rs builds it.
  const writes = requestsSince(requestsBefore).filter((request) => request.method !== "GET");
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "POST", path: `${WORK_ITEMS}/$Issue`, authorized: true });
  expect(writes[0]?.query).toEqual({ "api-version": "7.1" });
  const sent = bodiesSince(bodiesBefore);
  expect(sent).toHaveLength(1);
  expect(sent[0]?.contentType).toContain("application/json-patch+json");
  expect(sent[0]?.body).toEqual([
    { op: "add", path: "/fields/System.Title", value: "Dark mode for the tray" },
    { op: "add", path: "/fields/System.Description", value: `Line one &amp; &lt;two&gt;<br>Line three<br><br>${ATTRIBUTION}` },
    { op: "add", path: "/fields/System.Tags", value: "ui; docs" },
    { op: "add", path: "/fields/System.AssignedTo", value: "bo@example.test" },
  ]);

  // The answer is the work item as the tracker stored it.
  expect(created).toMatchObject({
    tracker: "azure_devops",
    scope: SCOPE,
    title: "Dark mode for the tray",
    state: { name: "New", category: "open" },
    comments: [],
  });
  expect(created.body).toContain("Line one");
  expect(created.body).toContain("Line three");
  expect(created.labels.map((label) => label.name)).toEqual(["ui", "docs"]);
  expect(created.assignees.map((assignee) => assignee.login)).toEqual(["bo@example.test"]);
  expect(created.states?.map((state) => state.name)).toEqual(["New", "Active", "Resolved", "Closed"]);

  // The tracker holds exactly one new work item, with those fields.
  expect(azure.state.issues).toHaveLength(itemsBefore + 1);
  expect(held(created.key)).toMatchObject({
    title: "Dark mode for the tray",
    body: `Line one &amp; &lt;two&gt;<br>Line three<br><br>${ATTRIBUTION}`,
    labels: ["ui", "docs"],
    assignee: "bo@example.test",
    workItemType: "Issue",
  });

  // A read of the new work item through the service answers the same fields.
  const read = await readItem(created.key);
  expect(read).toMatchObject({ key: created.key, title: "Dark mode for the tray", comments: [], comment_count: 0 });
  expect(read.labels.map((label) => label.name)).toEqual(["ui", "docs"]);
  expect(read.assignees.map((assignee) => assignee.login)).toEqual(["bo@example.test"]);
  expect(read.body).toContain("Line three");

  expect(azure.requests.every((request) => request.authorized)).toBe(true);
  expect(JSON.stringify(azure.requests)).not.toContain(TOKEN_LEAK);
  expect(JSON.stringify(azure.bodies)).not.toContain(TOKEN_LEAK);
});

test("a title-only create sends the title and the default attribution", async () => {
  const bodiesBefore = azure.bodies.length;
  const created = await createItem({ title: "Only a title" });
  const sent = bodiesSince(bodiesBefore);
  expect(sent).toHaveLength(1);
  expect(sent[0]?.body).toEqual([
    { op: "add", path: "/fields/System.Title", value: "Only a title" },
    { op: "add", path: "/fields/System.Description", value: ATTRIBUTION },
  ]);
  expect(created).toMatchObject({ title: "Only a title", labels: [], assignees: [], comments: [] });
  expect(held(created.key)).toMatchObject({ title: "Only a title", labels: [], body: ATTRIBUTION });
  expect(held(created.key)?.assignee ?? null).toBeNull();
});

test("a refused create sends nothing and stores nothing", async () => {
  const requestsBefore = azure.requests.length;
  const bodiesBefore = azure.bodies.length;
  const itemsBefore = azure.state.issues.map((issue) => issue.id);

  const refusals: { name: string; input: Record<string, unknown>; message: string }[] = [
    { name: "blank title", input: { title: "   " }, message: "The issue needs a title." },
    { name: "title over 256 characters", input: { title: "t".repeat(257) }, message: "The title is over 256 characters." },
    { name: "title with a line break", input: { title: "one\ntwo" }, message: "A title is one line." },
    { name: "body over 64 KiB", input: { title: "Big", body: "b".repeat(65_537) }, message: "The issue body is over 64 KiB." },
    {
      name: "more than 50 labels",
      input: { title: "Labels", labels: Array.from({ length: 51 }, (_, index) => `tag${index}`) },
      message: "You can set at most 50 labels.",
    },
    { name: "an empty label", input: { title: "Labels", labels: [""] }, message: "A label name is empty, too long or has control characters." },
    {
      name: "more than 25 assignees",
      input: { title: "People", assignees: Array.from({ length: 26 }, (_, index) => `p${index}@example.test`) },
      message: "You can assign at most 25 people.",
    },
    {
      name: "two assignees (Azure DevOps takes one)",
      input: { title: "People", assignees: ["ann@example.test", "bo@example.test"] },
      message: "Azure DevOps assigns one person to a work item.",
    },
    {
      name: "a tag with a semicolon",
      input: { title: "Labels", labels: ["a;b"] },
      message: "Azure DevOps cannot use a label with a semicolon in it.",
    },
  ];
  for (const refusal of refusals) {
    const message = await failure("POST", "/api/issues/item/create", { tracker: "azure_devops", scope: SCOPE, ...refusal.input });
    expect(message, refusal.name).toContain("400");
    expect(message, refusal.name).toContain(refusal.message);
  }

  // Not one request reached the tracker, no body was read and the set of work items is as it was.
  expect(azure.requests).toHaveLength(requestsBefore);
  expect(azure.bodies).toHaveLength(bodiesBefore);
  expect(azure.state.issues.map((issue) => issue.id)).toEqual(itemsBefore);
});

test("a comment is one POST of its text, answers the stored comment, and the item read lists it", async () => {
  const key = await ownItem("Comment target");
  const requestsBefore = azure.requests.length;
  const bodiesBefore = azure.bodies.length;
  const text = "Looks good.\nSecond **line** with <b>markup</b>.";

  const written = await comment(key, text);

  const sent = requestsSince(requestsBefore);
  expect(sent).toHaveLength(1);
  expect(sent[0]).toMatchObject({ method: "POST", path: `/acme/Orbyn/_apis/wit/workItems/${key}/comments`, authorized: true });
  expect(sent[0]?.query).toEqual({ format: "markdown", "api-version": "7.1-preview.4" });
  const bodies = bodiesSince(bodiesBefore);
  expect(bodies).toHaveLength(1);
  expect(bodies[0]?.contentType).toContain("application/json");
  expect(bodies[0]?.body).toEqual({ text });

  // The answer is the comment as the tracker stored it, by its numeric id and the connected person.
  const stored = held(key)?.comments ?? [];
  expect(stored).toHaveLength(1);
  expect(written).toMatchObject({ id: String(stored[0]?.id), body: text, author: { login: "ann@example.test" } });
  expect(written.created_at).not.toBe("");

  // A read of the work item lists it, once, and counts it.
  const read = await readItem(key);
  expect(read.comments.map((row) => [row.id, row.body])).toEqual([[written.id, text]]);
  expect(read.comment_count).toBe(1);
  expect(JSON.stringify(azure.bodies)).not.toContain(TOKEN_LEAK);
});

test("a refused comment sends nothing and leaves the comments as they were", async () => {
  const key = await ownItem("Refused comments");
  const seeded = await comment(key, "One that exists.");
  const requestsBefore = azure.requests.length;
  const commentsBefore = JSON.stringify(held(key)?.comments);

  const blank = await failure("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key, body: "  \n\t " });
  expect(blank).toContain("400");
  expect(blank).toContain("The comment is empty.");
  const oversized = await failure("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key, body: "c".repeat(65_537) });
  expect(oversized).toContain("400");
  expect(oversized).toContain("The comment is over 64 KiB.");
  const badKey = await failure("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key: "abc", body: "Hello" });
  expect(badKey).toContain("400");
  expect(badKey).toContain("An Azure DevOps work item key is a number.");

  expect(azure.requests).toHaveLength(requestsBefore);
  expect(JSON.stringify(held(key)?.comments)).toBe(commentsBefore);
  // The one comment that was written is still the only one the service lists.
  expect((await readItem(key)).comments.map((row) => row.id)).toEqual([seeded.id]);

  // A work item the tracker does not have is its answer, not ours: one POST is sent and nothing is stored.
  const missingKey = String(Math.max(...azure.state.issues.map((issue) => issue.id)) + 1000);
  const writesBefore = requestsSince(0).filter((request) => request.method === "POST").length;
  const missing = await failure("POST", "/api/issues/item/comment", { tracker: "azure_devops", scope: SCOPE, key: missingKey, body: "Anyone there?" });
  expect(missing).toContain("404");
  expect(requestsSince(0).filter((request) => request.method === "POST")).toHaveLength(writesBefore + 1);
  expect(held(missingKey)).toBeUndefined();
});

test("a reaction on a comment is a PUT, taking it back is a DELETE, and both repeat without harm", async () => {
  const key = await ownItem("React target");
  const written = await comment(key, "React to this.");
  const marker = `${key}:${written.id}:like`;
  const path = `/acme/Orbyn/_apis/wit/workItems/${key}/comments/${written.id}/reactions/like`;
  const bodiesBefore = azure.bodies.length;

  // On: one PUT with no body and the preview-1 version, then the work item read back.
  let requestsBefore = azure.requests.length;
  const added = await react(key, written.id, "thumbs_up", true);
  const putRequests = requestsSince(requestsBefore).filter((request) => request.method !== "GET");
  expect(putRequests).toHaveLength(1);
  expect(putRequests[0]).toMatchObject({ method: "PUT", path, authorized: true });
  expect(putRequests[0]?.query).toEqual({ "api-version": "7.1-preview.1" });
  expect(azure.reactions.has(marker)).toBe(true);
  expect(added).toMatchObject({ tracker: "azure_devops", scope: SCOPE, key });
  expect(added.comments.map((row) => row.id)).toEqual([written.id]);
  // Azure DevOps reports reactions on comments, not on the work item, so the issue carries none.
  expect(added.reactions ?? null).toBeNull();
  // A reaction carries no body: the stand-in read exactly one, and it was empty.
  expect(bodiesSince(bodiesBefore).map((sent) => sent.body)).toEqual([{}]);

  // The same call twice leaves one reaction and answers the same issue.
  const again = await react(key, written.id, "thumbs_up", true);
  expect([...azure.reactions].filter((entry) => entry === marker)).toHaveLength(1);
  expect(again.comments.map((row) => row.id)).toEqual([written.id]);

  // Off: one DELETE of the same path.
  requestsBefore = azure.requests.length;
  await react(key, written.id, "thumbs_up", false);
  const deletes = requestsSince(requestsBefore).filter((request) => request.method !== "GET");
  expect(deletes).toHaveLength(1);
  expect(deletes[0]).toMatchObject({ method: "DELETE", path, authorized: true });
  expect(azure.reactions.has(marker)).toBe(false);

  // Taking back what is not there is the tracker's 404, which the service answers as done.
  requestsBefore = azure.requests.length;
  const gone = await react(key, written.id, "thumbs_up", false);
  expect(requestsSince(requestsBefore).filter((request) => request.method === "DELETE")).toHaveLength(1);
  expect(gone.comments.map((row) => row.id)).toEqual([written.id]);
  expect(azure.reactions.has(marker)).toBe(false);
});

test("the six reactions Azure DevOps has go out under its own names", async () => {
  const key = await ownItem("Reaction names");
  const written = await comment(key, "Every reaction.");
  const names: [string, string][] = [
    ["thumbs_up", "like"],
    ["thumbs_down", "dislike"],
    ["laugh", "smile"],
    ["hooray", "hooray"],
    ["confused", "confused"],
    ["heart", "heart"],
  ];
  for (const [reaction, kind] of names) {
    const before = azure.requests.length;
    await react(key, written.id, reaction, true);
    const put = requestsSince(before).find((request) => request.method === "PUT");
    expect(put?.path, reaction).toBe(`/acme/Orbyn/_apis/wit/workItems/${key}/comments/${written.id}/reactions/${kind}`);
    expect(azure.reactions.has(`${key}:${written.id}:${kind}`), reaction).toBe(true);
  }
});

test("a reaction Azure DevOps cannot take is refused and nothing is sent", async () => {
  const key = await ownItem("Refused reactions");
  const written = await comment(key, "No reaction here.");
  const requestsBefore = azure.requests.length;
  const heldBefore = [...azure.reactions].sort();
  const base = { tracker: "azure_devops", scope: SCOPE, key };

  // A work item itself takes no reaction.
  const onItem = await failure("POST", "/api/issues/item/react", { ...base, reaction: "thumbs_up", on: true });
  expect(onItem).toContain("400");
  expect(onItem).toContain("Azure DevOps reactions go on comments only.");
  // Two of the eight reactions do not exist there, and the refusal names the six that do.
  for (const reaction of ["rocket", "eyes"]) {
    const refused = await failure("POST", "/api/issues/item/react", { ...base, comment_id: written.id, reaction, on: true });
    expect(refused, reaction).toContain("400");
    expect(refused, reaction).toContain("Azure DevOps has no such reaction. It has: thumbs_up, thumbs_down, laugh, hooray, confused, heart.");
  }
  // A comment id is a number of up to 19 digits.
  for (const commentId of ["abc", "1/2", "12345678901234567890"]) {
    const refused = await failure("POST", "/api/issues/item/react", { ...base, comment_id: commentId, reaction: "heart", on: true });
    expect(refused, commentId).toContain("400");
    expect(refused, commentId).toContain("That comment id is not an Azure DevOps comment.");
  }

  expect(azure.requests).toHaveLength(requestsBefore);
  expect([...azure.reactions].sort()).toEqual(heldBefore);

  // A comment the work item does not have is the tracker's answer: one PUT is sent and no reaction is held.
  const missingId = String(Number(written.id) + 100_000);
  const before = azure.requests.length;
  const missing = await failure("POST", "/api/issues/item/react", { ...base, comment_id: missingId, reaction: "heart", on: true });
  expect(missing).toContain("404");
  expect(requestsSince(before).filter((request) => request.method === "PUT")).toHaveLength(1);
  expect([...azure.reactions].sort()).toEqual(heldBefore);
});
