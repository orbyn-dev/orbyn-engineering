import { randomUUID } from "node:crypto";
import { expect, test, type Page, type Response } from "@playwright/test";
import { startProject, type Service } from "./service";
import { frameEvidence } from "./frame-evidence";
import {
  AZURE_STANDIN_TOKEN,
  LINEAR_STANDIN_TOKEN,
  startAzureStandIn,
  startLinearStandIn,
  type AzureStandIn,
  type LinearIssueFixture,
  type LinearStandIn,
  type RecordedRequest,
} from "./tracker-standin";

/**
 * The Issues page against Linear, in a browser, through a real `orbynd` (`ORBYN_ISSUES=1`) and the Linear stand-in
 * (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_LINEAR`. The API key goes into the in-memory
 * credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`). No browser route is mocked: every control sends the service's real
 * route, the service sends the real GraphQL documents, and the stand-in records each operation with its variables.
 *
 * The Azure DevOps stand-in is connected too, only so the New issue dialog has two trackers and its tracker menu is a real
 * choice.
 *
 * Covered: the page of one issue (title, description, labels, assignee, comment, state); the label picker's candidate read and
 * its one `issueUpdate` of the whole set of label ids; the assignee picker (Linear takes one user id); the State menu's own
 * workflow states, one write each way; the description pencil; the comment box; and the New issue dialog with a label and an
 * assignee.
 * Not covered: a template (the fixture has none), reactions, a refused or failing write, phone width.
 *
 * Every test seeds an issue of its own through the stand-in's state, so none depends on another having run.
 */

test.setTimeout(60_000);

const WINDOW = { width: 1500, height: 1000 };
const SCOPE = "ENG";
const TEAM_ID = "team-eng";
const ANN = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const BO = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const CY = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const NOW = "2026-11-10T00:00:00Z";

let service: Service;
let linear: LinearStandIn;
let azure: AzureStandIn;
let counter = 0;

const unique = (label: string) => `${label} ${Date.now().toString(36)}-${++counter}`;
const urlOf = (key: string) => `${service.page}#/issues/linear/${SCOPE}/${key}`;
const isPost = (path: string) => (response: Response) => response.request().method() === "POST" && new URL(response.url()).pathname === path;
const isGet = (path: string) => (response: Response) => response.request().method() === "GET" && new URL(response.url()).pathname === path;

/** How many POSTs to one service route the page has sent since this was called. */
function countPosts(page: Page, path: string): () => number {
  let count = 0;
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === path) count += 1;
  });
  return () => count;
}

const since = (from: number): RecordedRequest[] => linear.requests.slice(from);
const withOperation = (from: number, operation: string) => since(from).filter((request) => request.operation === operation);
const stored = (key: string) => linear.state.issues.find((issue) => issue.key === key);

/** One issue of this test's own, in the stand-in's state, numbered the way a create would number it. */
function seed(options: { title?: string; body?: string; state?: string; labels?: string[]; assignee?: string | null; comments?: LinearIssueFixture["comments"] } = {}): LinearIssueFixture {
  const next = linear.state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
  const issue: LinearIssueFixture = {
    id: randomUUID(),
    key: `${SCOPE}-${next}`,
    title: options.title ?? unique("Seeded issue"),
    body: options.body ?? "Seeded for a page test.",
    state: options.state ?? "In Progress",
    labels: options.labels ?? [],
    assignee: options.assignee ?? null,
    author: ANN,
    createdAt: NOW,
    updatedAt: NOW,
    comments: options.comments ?? [],
    reactions: [],
  };
  linear.state.issues.push(issue);
  return issue;
}

async function openIssue(page: Page, issue: LinearIssueFixture): Promise<void> {
  await page.goto(urlOf(issue.key));
  await expect(page.getByRole("heading", { name: issue.title, exact: true })).toBeVisible({ timeout: 30_000 });
}

test.beforeAll(async () => {
  linear = await startLinearStandIn();
  azure = await startAzureStandIn();
  // builtUi: false: New issue is a write that needs the dev-preview person key, which a production build lacks without a desktop shell
  ({ service } = await startProject({
    issues: true,
    builtUi: false,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin,
      ORBYN_E2E_TRACKER_ORIGIN_AZURE: azure.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));
  const connected = await service.api<{ tracker: string; connected: boolean; scope?: string | null }>(
    "POST",
    "/api/issues/trackers/linear/connect",
    { scope: SCOPE, token: LINEAR_STANDIN_TOKEN },
  );
  expect(connected).toMatchObject({ tracker: "linear", connected: true, scope: SCOPE });
  const other = await service.api<{ tracker: string; connected: boolean }>(
    "POST",
    "/api/issues/trackers/azure_devops/connect",
    { host: "https://dev.azure.com", scope: "acme/Orbyn", token: AZURE_STANDIN_TOKEN },
  );
  expect(other).toMatchObject({ tracker: "azure_devops", connected: true });
});
test.afterAll(async () => {
  await service?.stop();
  await linear?.stop();
  await azure?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

test("the issue page opens at its own address and shows the issue's title, description, labels, assignee and comment", async ({ page }) => {
  const issue = seed({
    body: "The tray icon vanishes after sleep.",
    labels: ["bug", "docs"],
    assignee: BO,
    comments: [{ id: `c-${randomUUID()}`, body: "I can reproduce it on Windows.", author: ANN, createdAt: NOW }],
  });
  await openIssue(page, issue);
  await expect(page).toHaveURL(new RegExp(`#/issues/linear/${SCOPE}/${issue.key}$`));
  await expect(page.locator(".page-sub")).toContainText(`${issue.key} · Linear · ${SCOPE}`);
  await expect(page.locator(".iss-body").first()).toContainText("The tray icon vanishes after sleep.");
  await expect(page.getByText("I can reproduce it on Windows.")).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts).toContainText("Linear");
  await expect(facts.locator(".iss-label")).toHaveText(["bug", "docs"]);
  // Linear names a person by display name.
  await expect(facts.locator(".iss-person")).toHaveCount(1);
  await expect(facts.locator(".iss-person")).toContainText("Bo");
  await expect(page.getByRole("button", { name: "State: In Progress" })).toBeVisible();
});

test("the label picker reads the real candidates and applies the whole set of label ids in one issueUpdate", async ({ page }) => {
  const issue = seed({ labels: ["bug"] });
  await openIssue(page, issue);
  const facts = page.getByRole("group", { name: "Facts" });
  const change = page.getByRole("button", { name: "Change labels" });
  await expect(change).toBeEnabled();
  const asked = page.waitForResponse(isGet("/api/issues/candidates"));
  await change.click();
  const answer = await asked;
  expect(answer.status()).toBe(200);
  expect(new URL(answer.url()).searchParams.get("tracker")).toBe("linear");
  expect(new URL(answer.url()).searchParams.get("scope")).toBe(SCOPE);
  // The team's labels, and its members by user id with the display name a read reports as the login.
  const candidates = (await answer.json()) as { labels: { name: string }[]; assignees: { login: string; id: string }[]; truncated: boolean };
  expect(candidates.labels.map((label) => label.name)).toEqual(["bug", "ui", "docs", "shared"]);
  expect(candidates.assignees.map((who) => [who.login, who.id])).toEqual([["Ann", ANN], ["Bo", BO], ["Cy", CY]]);
  expect(candidates.truncated).toBe(false);

  const picker = page.getByRole("group", { name: "Change labels" });
  await expect(picker.getByRole("checkbox", { name: "bug", exact: true })).toBeChecked();
  await expect(picker.getByRole("checkbox", { name: "docs", exact: true })).not.toBeChecked();
  await picker.getByRole("checkbox", { name: "docs", exact: true }).check();
  const from = linear.requests.length;
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await picker.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "linear", scope: SCOPE, key: issue.key, labels: ["bug", "docs"] });
  expect(posts()).toBe(1);
  await expect(page.getByRole("group", { name: "Change labels" })).toHaveCount(0);
  await expect(facts.locator(".iss-label")).toHaveText(["bug", "docs"]);

  // One mutation reached Linear: the issue's own id and the whole set of label ids.
  const mutations = withOperation(from, "OrbynIssueUpdate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]).toMatchObject({ method: "POST", path: "/graphql", authorized: true });
  expect(mutations[0]?.variables).toEqual({ id: issue.id, input: { labelIds: ["label-bug", "label-docs"] } });
  expect(stored(issue.key)?.labels).toEqual(["bug", "docs"]);
});

test("the assignee picker moves the one assignee, and one issueUpdate carries the user id", async ({ page }) => {
  const issue = seed({ assignee: BO });
  await openIssue(page, issue);
  const facts = page.getByRole("group", { name: "Facts" });
  const people = page.getByRole("button", { name: "Change assignees" });
  await expect(people).toBeEnabled();
  await people.click();
  // Linear holds one person: the picker says so and offers radios, not checkboxes.
  const who = page.getByRole("group", { name: "Assign one person" });
  // The current assignee is listed first by display name; a candidate carries the account name after it.
  const bo = who.getByRole("radio", { name: "Bo", exact: true });
  await expect(bo).toBeChecked();
  const ann = who.getByRole("radio", { name: "Ann · ann", exact: true });
  await expect(ann).not.toBeChecked();
  await frameEvidence(page, "issue-write-assignee-single-one");
  // One pick replaces the person: Bo is no longer chosen, and the picker says who replaces whom.
  await ann.check();
  await expect(ann).toBeChecked();
  await expect(bo).not.toBeChecked();
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(1);
  await expect(who).toContainText("Choosing Ann replaces Bo.");
  await frameEvidence(page, "issue-write-assignee-single-replace");
  const from = linear.requests.length;
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await who.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "linear", scope: SCOPE, key: issue.key, assignees: [ANN] });
  expect(posts()).toBe(1);
  await expect(page.getByRole("group", { name: "Assign one person" })).toHaveCount(0);
  await expect(facts.locator(".iss-person")).toHaveCount(1);
  await expect(facts.locator(".iss-person")).toContainText("Ann");
  await expect(facts.locator(".iss-person")).not.toContainText("Bo");

  const mutations = withOperation(from, "OrbynIssueUpdate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]?.variables).toEqual({ id: issue.id, input: { assigneeId: ANN } });
  expect(stored(issue.key)?.assignee).toBe(ANN);
});

test("the assignee picker offers one person at a time with an Unassign row, and Unassign clears the assignee in one issueUpdate", async ({ page }) => {
  // The service's two-assignee refusal is covered in linear-issue-writes; the picker no longer lets a second person be chosen.
  const issue = seed({ assignee: BO });
  await openIssue(page, issue);
  const facts = page.getByRole("group", { name: "Facts" });
  await page.getByRole("button", { name: "Change assignees" }).click();
  const who = page.getByRole("group", { name: "Assign one person" });
  await expect(who.getByRole("checkbox")).toHaveCount(0);
  await expect(who.getByRole("radio", { name: "Bo", exact: true })).toBeChecked();
  await expect(who.getByRole("radio", { name: "Ann · ann", exact: true })).not.toBeChecked();
  // The issue has an assignee, so the list starts with an Unassign row, which is not the chosen one yet.
  const unassign = who.getByRole("radio", { name: "Unassign", exact: true });
  await expect(unassign).toBeVisible();
  await expect(unassign).not.toBeChecked();
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(1);
  // Picking Unassign leaves nobody chosen.
  await unassign.check();
  await expect(unassign).toBeChecked();
  await expect(who.getByRole("radio", { name: "Bo", exact: true })).not.toBeChecked();
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(1);

  const from = linear.requests.length;
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await who.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "linear", scope: SCOPE, key: issue.key, assignees: [] });
  expect(posts()).toBe(1);
  await expect(page.getByRole("group", { name: "Assign one person" })).toHaveCount(0);
  await expect(facts.locator(".iss-person")).toHaveCount(0);

  // One mutation set the assignee id to null, which is how Linear clears it, and the issue holds nobody.
  const mutations = withOperation(from, "OrbynIssueUpdate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]?.variables).toEqual({ id: issue.id, input: { assigneeId: null } });
  expect(stored(issue.key)?.assignee).toBeNull();
});

test("the State menu moves the issue through the team's workflow states, one write each way", async ({ page }) => {
  const issue = seed({ state: "In Progress" });
  await openIssue(page, issue);
  const from = linear.requests.length;
  const posts = countPosts(page, "/api/issues/item/state");
  await page.getByRole("button", { name: "State: In Progress" }).click();
  const menu = page.getByRole("menu", { name: "Change the state" });
  // The team's own workflow states, with the current one marked.
  await expect(menu.getByRole("menuitem").filter({ hasText: /^(Todo|In Progress|In Review|Done)$/ })).toHaveText(["Todo", "In Progress", "In Review", "Done"]);
  await expect(menu.getByRole("menuitem", { name: "In Progress", exact: true })).toHaveAttribute("aria-current", "true");
  const closing = page.waitForResponse(isPost("/api/issues/item/state"));
  await menu.getByRole("menuitem", { name: "Done", exact: true }).click();
  const closed = await closing;
  expect(closed.status()).toBe(200);
  expect(closed.request().postDataJSON()).toMatchObject({ tracker: "linear", scope: SCOPE, key: issue.key, state: "Done" });
  await expect(page.getByRole("button", { name: "State: Done" })).toBeVisible();
  expect(stored(issue.key)?.state).toBe("Done");

  await page.getByRole("button", { name: "State: Done" }).click();
  const reopening = page.waitForResponse(isPost("/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "In Progress", exact: true }).click();
  const reopened = await reopening;
  expect(reopened.status()).toBe(200);
  expect(reopened.request().postDataJSON()).toMatchObject({ tracker: "linear", scope: SCOPE, key: issue.key, state: "In Progress" });
  await expect(page.getByRole("button", { name: "State: In Progress" })).toBeVisible();
  expect(stored(issue.key)?.state).toBe("In Progress");

  // Two route writes, two mutations, each the issue's id and one state id.
  expect(posts()).toBe(2);
  const mutations = withOperation(from, "OrbynIssueUpdate");
  expect(mutations.map((request) => request.variables)).toEqual([
    { id: issue.id, input: { stateId: "state-done" } },
    { id: issue.id, input: { stateId: "state-progress" } },
  ]);
});

test("the description pencil saves one update", async ({ page }) => {
  const issue = seed({ body: "Old description." });
  await openIssue(page, issue);
  const pencil = page.getByRole("button", { name: "Edit description" });
  await expect(pencil).toBeEnabled();
  await pencil.click();
  const box = page.getByRole("textbox", { name: "Description" });
  await expect(box).toHaveValue("Old description.");
  const body = "Edited from the page.\n\nSecond paragraph.";
  await box.fill(body);
  const from = linear.requests.length;
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "linear", scope: SCOPE, key: issue.key, body });
  expect(posts()).toBe(1);
  await expect(page.getByRole("textbox", { name: "Description" })).toHaveCount(0);
  await expect(page.locator(".iss-body").first()).toContainText("Edited from the page.");
  await expect(page.locator(".iss-body").first()).toContainText("Second paragraph.");

  const mutations = withOperation(from, "OrbynIssueUpdate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]?.variables).toEqual({ id: issue.id, input: { description: body } });
  expect(stored(issue.key)?.body).toBe(body);
});

test("the comment box posts one comment", async ({ page }) => {
  const issue = seed();
  await openIssue(page, issue);
  const form = page.getByRole("form", { name: "Comment" });
  const box = form.getByRole("textbox", { name: "Comment" });
  const body = unique("Checked against the stand-in");
  await box.fill(body);
  const from = linear.requests.length;
  const posts = countPosts(page, "/api/issues/item/comment");
  const written = page.waitForResponse(isPost("/api/issues/item/comment"));
  await form.getByRole("button", { name: "Comment", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(posts()).toBe(1);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "linear", scope: SCOPE, key: issue.key, body });
  const result = (await answer.json()) as { id: string; author: { login: string } | null; body: string };
  expect(result).toMatchObject({ author: { login: "Ann" }, body });
  await expect(box).toHaveValue("");
  await expect(page.getByText(body, { exact: true })).toBeVisible();

  const mutations = withOperation(from, "OrbynCommentCreate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]?.variables).toEqual({ input: { issueId: issue.id, body } });
  expect(stored(issue.key)?.comments.map((comment) => comment.body)).toEqual([body]);
});

test("New issue creates one issue with a label and an assignee, and opens it", async ({ page }) => {
  const title = unique("Dark mode for the tray");
  await page.goto(`${service.page}#/issues`);
  await page.getByRole("button", { name: "New issue", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New issue" });
  await expect(dialog).toBeVisible();
  // Two trackers are connected, so the tracker menu is a real choice: pick Linear.
  await dialog.getByRole("button", { name: /^Tracker:/ }).click();
  await page.getByRole("menu", { name: "Tracker" }).getByRole("menuitem", { name: `Linear · ${SCOPE}`, exact: true }).click();
  await expect(dialog.getByRole("button", { name: `Tracker: Linear · ${SCOPE}` })).toBeVisible();
  await dialog.getByRole("textbox", { name: "Title" }).fill(title);
  await dialog.getByRole("textbox", { name: "Description" }).fill("Steps: sleep the machine.\n\nThen wake it.");

  await dialog.getByRole("button", { name: "Choose labels" }).click();
  const labels = dialog.getByRole("group", { name: "Choose labels" });
  await labels.getByRole("checkbox", { name: "ui", exact: true }).check();
  await labels.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("group", { name: "Choose labels" })).toHaveCount(0);
  await expect(dialog.locator(".iss-new-chosen .iss-label")).toHaveText(["ui"]);

  await dialog.getByRole("button", { name: "Choose assignees" }).click();
  const people = dialog.getByRole("group", { name: "Assign one person" });
  await expect(people.getByRole("checkbox")).toHaveCount(0);
  await people.getByRole("radio", { name: "Ann · ann", exact: true }).check();
  await people.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("group", { name: "Assign one person" })).toHaveCount(0);

  const from = linear.requests.length;
  const count = linear.state.issues.length;
  const posts = countPosts(page, "/api/issues/item/create");
  const written = page.waitForResponse(isPost("/api/issues/item/create"));
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(posts()).toBe(1);
  expect(answer.request().postDataJSON()).toEqual({
    tracker: "linear",
    scope: SCOPE,
    title,
    body: "Steps: sleep the machine.\n\nThen wake it.",
    labels: ["ui"],
    assignees: [ANN],
  });
  const made = (await answer.json()) as { key: string; title: string };
  expect(made.title).toBe(title);

  // One issueCreate reached Linear, with the team id, the label id and the user id, and Linear holds one more issue.
  const mutations = withOperation(from, "OrbynIssueCreate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]?.variables).toEqual({
    input: { teamId: TEAM_ID, title, description: "Steps: sleep the machine.\n\nThen wake it.\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)", labelIds: ["label-ui"], assigneeId: ANN },
  });
  expect(linear.state.issues).toHaveLength(count + 1);
  expect(stored(made.key)).toMatchObject({ title, labels: ["ui"], assignee: ANN });

  // The dialog closes and the new issue's own page opens, showing what was created.
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(new RegExp(`#/issues/linear/${SCOPE}/${made.key}$`));
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts.locator(".iss-label")).toHaveText(["ui"]);
  await expect(facts.locator(".iss-person")).toContainText("Ann");
});
