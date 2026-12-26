import { isAzureWiqlRead } from "./service/azureRequests";
import { expect, test, type Page, type Response } from "@playwright/test";
import { startProject, type Service } from "./service";
import {
  AZURE_STANDIN_TOKEN,
  LINEAR_STANDIN_TOKEN,
  startAzureStandIn,
  startLinearStandIn,
  type AzureCommentFixture,
  type AzureIssueFixture,
  type AzureStandIn,
  type LinearStandIn,
} from "./tracker-standin";

/**
 * The Issues page against Azure DevOps, in a browser, through a real `orbynd` (`ORBYN_ISSUES=1`) and the Azure DevOps
 * stand-in (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_AZURE`. The PAT goes into the in-memory
 * credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`). No browser route is mocked: every control sends the service's real
 * route, the service builds the real REST call, and the stand-in records the request and the JSON patch it read.
 *
 * The Linear stand-in is connected too, only so the New issue dialog has two trackers and its tracker menu is a real choice.
 *
 * Covered: the page of one work item (title, description, labels, assignee, comment, state); the label picker's candidate read
 * and its one update of the whole set; the assignee picker (Azure DevOps takes one person); the State menu's own states, one
 * write each way; the description pencil; the comment box; and the New issue dialog with a label and an assignee.
 * Not covered: a template (Azure DevOps answers none), reactions, a refused or failing write, phone width.
 *
 * Every test seeds a work item of its own through the stand-in's state, so none depends on another having run.
 */

test.setTimeout(60_000);

const WINDOW = { width: 1500, height: 1000 };
const SCOPE = "acme/Orbyn";
const WORK_ITEMS = `/${SCOPE}/_apis/wit/workitems`;
const ANN = "ann@example.test";
const BO = "bo@example.test";
const NOW = "2026-11-10T00:00:00Z";

let service: Service;
let azure: AzureStandIn;
let linear: LinearStandIn;
let counter = 0;

const unique = (label: string) => `${label} ${Date.now().toString(36)}-${++counter}`;
const urlOf = (id: number) => `${service.page}#/issues/azure_devops/${encodeURIComponent(SCOPE)}/${id}`;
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

const writesSince = (from: number) => azure.requests.slice(from).filter((request) => request.method !== "GET" && !isAzureWiqlRead(SCOPE, request));
const patchBodiesSince = (from: number) => azure.bodies.slice(from).filter((sent) => sent.method === "PATCH");
const held = (id: number) => azure.state.issues.find((issue) => issue.id === id);

function nextCommentId(): number {
  return azure.state.issues.reduce((max, issue) => Math.max(max, ...issue.comments.map((comment) => comment.id)), 0) + 1;
}

/** One work item of this test's own, in the stand-in's state, numbered the way a create would number it. */
function seed(options: { title?: string; body?: string; state?: string; labels?: string[]; assignee?: string | null; comments?: AzureCommentFixture[] } = {}): AzureIssueFixture {
  const issue: AzureIssueFixture = {
    id: azure.state.issues.reduce((max, one) => Math.max(max, one.id), 0) + 1,
    title: options.title ?? unique("Seeded work item"),
    body: options.body ?? "<p>Seeded for a page test.</p>",
    state: options.state ?? "Active",
    workItemType: "Bug",
    labels: options.labels ?? [],
    assignee: options.assignee ?? null,
    author: ANN,
    createdAt: NOW,
    updatedAt: NOW,
    comments: options.comments ?? [],
  };
  azure.state.issues.push(issue);
  return issue;
}

async function openItem(page: Page, issue: AzureIssueFixture): Promise<void> {
  await page.goto(urlOf(issue.id));
  await expect(page.getByRole("heading", { name: issue.title, exact: true })).toBeVisible({ timeout: 30_000 });
}

test.beforeAll(async () => {
  azure = await startAzureStandIn();
  linear = await startLinearStandIn();
  // builtUi: false: New issue is a write that needs the dev-preview person key, which a production build lacks without a desktop shell
  ({ service } = await startProject({
    issues: true,
    builtUi: false,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_AZURE: azure.origin,
      ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));
  const connected = await service.api<{ tracker: string; connected: boolean; scope?: string | null }>(
    "POST",
    "/api/issues/trackers/azure_devops/connect",
    { host: "https://dev.azure.com", scope: SCOPE, token: AZURE_STANDIN_TOKEN },
  );
  expect(connected).toMatchObject({ tracker: "azure_devops", connected: true, scope: SCOPE });
  const other = await service.api<{ tracker: string; connected: boolean }>("POST", "/api/issues/trackers/linear/connect", { scope: "ENG", token: LINEAR_STANDIN_TOKEN });
  expect(other).toMatchObject({ tracker: "linear", connected: true });
});
test.afterAll(async () => {
  await service?.stop();
  await azure?.stop();
  await linear?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

test("the issue page opens at its own address and shows the work item's title, description, labels, assignee and comment", async ({ page }) => {
  const issue = seed({
    body: "<p>The tray icon vanishes after sleep.</p>",
    labels: ["bug", "docs"],
    assignee: BO,
    comments: [{ id: nextCommentId(), body: "I can reproduce it on Windows.", author: ANN, createdAt: NOW }],
  });
  await openItem(page, issue);
  await expect(page).toHaveURL(new RegExp(`#/issues/azure_devops/acme%2FOrbyn/${issue.id}$`));
  await expect(page.locator(".page-sub")).toContainText(`Azure DevOps · ${SCOPE}`);
  await expect(page.locator(".iss-body").first()).toContainText("The tray icon vanishes after sleep.");
  await expect(page.getByText("I can reproduce it on Windows.")).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts).toContainText("Azure DevOps");
  await expect(facts.locator(".iss-label")).toHaveText(["bug", "docs"]);
  await expect(facts.locator(".iss-person")).toHaveCount(1);
  await expect(facts.locator(".iss-person")).toContainText(BO);
  await expect(page.getByRole("button", { name: "State: Active" })).toBeVisible();
});

test("the label picker reads the real candidates and applies the whole set in one update", async ({ page }) => {
  const issue = seed({ labels: ["bug"] });
  await openItem(page, issue);
  const facts = page.getByRole("group", { name: "Facts" });
  const change = page.getByRole("button", { name: "Change labels" });
  await expect(change).toBeEnabled();
  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  const asked = page.waitForResponse(isGet("/api/issues/candidates"));
  await change.click();
  const answer = await asked;
  expect(answer.status()).toBe(200);
  expect(new URL(answer.url()).searchParams.get("tracker")).toBe("azure_devops");
  expect(new URL(answer.url()).searchParams.get("scope")).toBe(SCOPE);
  // The stand-in's project tags, and the people its team lists by their unique name.
  const candidates = (await answer.json()) as { labels: { name: string }[]; assignees: { login: string; id: string }[]; truncated: boolean };
  expect(candidates.labels.map((label) => label.name)).toEqual(["bug", "ui", "docs"]);
  expect(candidates.assignees.map((who) => [who.login, who.id])).toEqual([[ANN, ANN], [BO, BO]]);
  expect(candidates.truncated).toBe(false);

  const picker = page.getByRole("group", { name: "Change labels" });
  await expect(picker.getByRole("checkbox", { name: "bug", exact: true })).toBeChecked();
  await expect(picker.getByRole("checkbox", { name: "ui", exact: true })).not.toBeChecked();
  await picker.getByRole("checkbox", { name: "ui", exact: true }).check();
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await picker.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), labels: ["bug", "ui"] });
  expect(posts()).toBe(1);
  await expect(page.getByRole("group", { name: "Change labels" })).toHaveCount(0);
  await expect(facts.locator(".iss-label")).toHaveText(["bug", "ui"]);

  // One PATCH reached the tracker: the whole tag set as one field of a JSON patch.
  const writes = writesSince(from);
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "PATCH", path: `${WORK_ITEMS}/${issue.id}`, authorized: true });
  const patches = patchBodiesSince(bodiesFrom);
  expect(patches).toHaveLength(1);
  expect(patches[0]?.contentType).toContain("application/json-patch+json");
  expect(patches[0]?.body).toEqual([{ op: "add", path: "/fields/System.Tags", value: "bug; ui" }]);
  expect(held(issue.id)?.labels).toEqual(["bug", "ui"]);
});

test("the assignee picker moves the one assignee, and one write carries the person's unique name", async ({ page }) => {
  const issue = seed({ assignee: BO });
  await openItem(page, issue);
  const facts = page.getByRole("group", { name: "Facts" });
  const people = page.getByRole("button", { name: "Change assignees" });
  await expect(people).toBeEnabled();
  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  await people.click();
  // Azure DevOps holds one person: the picker says so and offers radios, not checkboxes.
  const who = page.getByRole("group", { name: "Assign one person" });
  // The current assignee is listed first by her address; a candidate carries the display name after it.
  const bo = who.getByRole("radio", { name: BO, exact: true });
  await expect(bo).toBeChecked();
  const ann = who.getByRole("radio", { name: `${ANN} · Ann`, exact: true });
  await expect(ann).not.toBeChecked();
  // One pick replaces the person: Bo is no longer chosen, and the picker says who replaces whom.
  await ann.check();
  await expect(ann).toBeChecked();
  await expect(bo).not.toBeChecked();
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(1);
  await expect(who).toContainText(`Choosing ${ANN} replaces ${BO}.`);
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await who.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), assignees: [ANN] });
  expect(posts()).toBe(1);
  await expect(page.getByRole("group", { name: "Assign one person" })).toHaveCount(0);
  await expect(facts.locator(".iss-person")).toHaveCount(1);
  await expect(facts.locator(".iss-person")).toContainText(ANN);
  await expect(facts.locator(".iss-person")).not.toContainText(BO);

  const writes = writesSince(from);
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "PATCH", path: `${WORK_ITEMS}/${issue.id}`, authorized: true });
  expect(patchBodiesSince(bodiesFrom).map((sent) => sent.body)).toEqual([[{ op: "add", path: "/fields/System.AssignedTo", value: ANN }]]);
  expect(held(issue.id)?.assignee).toBe(ANN);
});

test("the assignee picker offers one person at a time with an Unassign row, and Unassign clears the assignee in one write", async ({ page }) => {
  // The service's two-assignee refusal is covered in azure-issue-writes; the picker no longer lets a second person be chosen.
  const issue = seed({ assignee: BO });
  await openItem(page, issue);
  const facts = page.getByRole("group", { name: "Facts" });
  await page.getByRole("button", { name: "Change assignees" }).click();
  const who = page.getByRole("group", { name: "Assign one person" });
  await expect(who.getByRole("checkbox")).toHaveCount(0);
  await expect(who.getByRole("radio", { name: BO, exact: true })).toBeChecked();
  await expect(who.getByRole("radio", { name: `${ANN} · Ann`, exact: true })).not.toBeChecked();
  // The issue has an assignee, so the list starts with an Unassign row, which is not the chosen one yet.
  const unassign = who.getByRole("radio", { name: "Unassign", exact: true });
  await expect(unassign).toBeVisible();
  await expect(unassign).not.toBeChecked();
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(1);
  // Picking Unassign leaves nobody chosen.
  await unassign.check();
  await expect(unassign).toBeChecked();
  await expect(who.getByRole("radio", { name: BO, exact: true })).not.toBeChecked();
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(1);

  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await who.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), assignees: [] });
  expect(posts()).toBe(1);
  await expect(page.getByRole("group", { name: "Assign one person" })).toHaveCount(0);
  await expect(facts.locator(".iss-person")).toHaveCount(0);

  // One PATCH wrote an empty AssignedTo, which is how Azure DevOps clears the field, and the work item holds nobody.
  const writes = writesSince(from);
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "PATCH", path: `${WORK_ITEMS}/${issue.id}`, authorized: true });
  expect(patchBodiesSince(bodiesFrom).map((sent) => sent.body)).toEqual([[{ op: "add", path: "/fields/System.AssignedTo", value: "" }]]);
  expect(held(issue.id)?.assignee).toBeNull();
});

test("the State menu moves the work item through the tracker's own states, one write each way", async ({ page }) => {
  const issue = seed({ state: "Active" });
  await openItem(page, issue);
  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  const posts = countPosts(page, "/api/issues/item/state");
  await page.getByRole("button", { name: "State: Active" }).click();
  const menu = page.getByRole("menu", { name: "Change the state" });
  // The type's own states, in its order, with the current one marked.
  await expect(menu.getByRole("menuitem")).toHaveText(["New", "Active", "Resolved", "Closed"]);
  await expect(menu.getByRole("menuitem", { name: "Active", exact: true })).toHaveAttribute("aria-current", "true");
  const closing = page.waitForResponse(isPost("/api/issues/item/state"));
  await menu.getByRole("menuitem", { name: "Closed", exact: true }).click();
  const closed = await closing;
  expect(closed.status()).toBe(200);
  expect(closed.request().postDataJSON()).toMatchObject({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), state: "Closed" });
  await expect(page.getByRole("button", { name: "State: Closed" })).toBeVisible();
  expect(held(issue.id)?.state).toBe("Closed");

  await page.getByRole("button", { name: "State: Closed" }).click();
  const reopening = page.waitForResponse(isPost("/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Active", exact: true }).click();
  const reopened = await reopening;
  expect(reopened.status()).toBe(200);
  expect(reopened.request().postDataJSON()).toMatchObject({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), state: "Active" });
  await expect(page.getByRole("button", { name: "State: Active" })).toBeVisible();
  expect(held(issue.id)?.state).toBe("Active");

  // Two route writes, two PATCHes, each a single System.State field.
  expect(posts()).toBe(2);
  expect(writesSince(from).map((request) => request.method)).toEqual(["PATCH", "PATCH"]);
  expect(patchBodiesSince(bodiesFrom).map((sent) => sent.body)).toEqual([
    [{ op: "add", path: "/fields/System.State", value: "Closed" }],
    [{ op: "add", path: "/fields/System.State", value: "Active" }],
  ]);
});

test("the description pencil saves one update", async ({ page }) => {
  const issue = seed({ body: "<p>Old description.</p>" });
  await openItem(page, issue);
  const pencil = page.getByRole("button", { name: "Edit description" });
  await expect(pencil).toBeEnabled();
  await pencil.click();
  const box = page.getByRole("textbox", { name: "Description" });
  await expect(box).toHaveValue(/^Old description\.\s*$/);
  const body = "Edited from the page.\nSecond line.";
  await box.fill(body);
  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  const posts = countPosts(page, "/api/issues/item/update");
  const written = page.waitForResponse(isPost("/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), body });
  expect(posts()).toBe(1);
  await expect(page.getByRole("textbox", { name: "Description" })).toHaveCount(0);
  await expect(page.locator(".iss-body").first()).toContainText("Edited from the page.");
  await expect(page.locator(".iss-body").first()).toContainText("Second line.");

  // One PATCH, the text escaped and its line break written as <br>, which is how the tracker stores a description.
  const writes = writesSince(from);
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "PATCH", path: `${WORK_ITEMS}/${issue.id}` });
  expect(patchBodiesSince(bodiesFrom).map((sent) => sent.body)).toEqual([
    [{ op: "add", path: "/fields/System.Description", value: "Edited from the page.<br>Second line." }],
  ]);
  expect(held(issue.id)?.body).toBe("Edited from the page.<br>Second line.");
});

test("the comment box posts one comment", async ({ page }) => {
  const issue = seed();
  await openItem(page, issue);
  const form = page.getByRole("form", { name: "Comment" });
  const box = form.getByRole("textbox", { name: "Comment" });
  const body = unique("Checked against the stand-in");
  await box.fill(body);
  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  const posts = countPosts(page, "/api/issues/item/comment");
  const written = page.waitForResponse(isPost("/api/issues/item/comment"));
  await form.getByRole("button", { name: "Comment", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(posts()).toBe(1);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "azure_devops", scope: SCOPE, key: String(issue.id), body });
  const stored = (await answer.json()) as { id: string; author: { login: string } | null; body: string };
  expect(stored).toMatchObject({ author: { login: ANN }, body });
  await expect(box).toHaveValue("");
  await expect(page.getByText(body, { exact: true })).toBeVisible();

  const writes = writesSince(from);
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "POST", path: `/${SCOPE}/_apis/wit/workItems/${issue.id}/comments`, authorized: true });
  expect(azure.bodies.slice(bodiesFrom).filter((sent) => sent.method === "POST" && !isAzureWiqlRead(SCOPE, sent)).map((sent) => sent.body)).toEqual([{ text: body }]);
  expect(held(issue.id)?.comments.map((comment) => comment.body)).toEqual([body]);
});

test("New issue creates one work item with a label and an assignee, and opens it", async ({ page }) => {
  const title = unique("Dark mode for the tray");
  await page.goto(`${service.page}#/issues`);
  await page.getByRole("button", { name: "New issue", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New issue" });
  await expect(dialog).toBeVisible();
  // Two trackers are connected, so the tracker menu is a real choice: pick Azure DevOps.
  await dialog.getByRole("button", { name: /^Tracker:/ }).click();
  await page.getByRole("menu", { name: "Tracker" }).getByRole("menuitem", { name: `Azure DevOps · ${SCOPE}`, exact: true }).click();
  await expect(dialog.getByRole("button", { name: `Tracker: Azure DevOps · ${SCOPE}` })).toBeVisible();
  await dialog.getByRole("textbox", { name: "Title" }).fill(title);
  await dialog.getByRole("textbox", { name: "Description" }).fill("Steps: sleep the machine.\nThen wake it.");

  await dialog.getByRole("button", { name: "Choose labels" }).click();
  const labels = dialog.getByRole("group", { name: "Choose labels" });
  await labels.getByRole("checkbox", { name: "ui", exact: true }).check();
  await labels.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("group", { name: "Choose labels" })).toHaveCount(0);
  await expect(dialog.locator(".iss-new-chosen .iss-label")).toHaveText(["ui"]);

  await dialog.getByRole("button", { name: "Choose assignees" }).click();
  const people = dialog.getByRole("group", { name: "Assign one person" });
  await expect(people.getByRole("checkbox")).toHaveCount(0);
  await people.getByRole("radio", { name: `${ANN} · Ann`, exact: true }).check();
  await people.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("group", { name: "Assign one person" })).toHaveCount(0);

  const from = azure.requests.length;
  const bodiesFrom = azure.bodies.length;
  const count = azure.state.issues.length;
  const posts = countPosts(page, "/api/issues/item/create");
  const written = page.waitForResponse(isPost("/api/issues/item/create"));
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(posts()).toBe(1);
  expect(answer.request().postDataJSON()).toEqual({
    tracker: "azure_devops",
    scope: SCOPE,
    title,
    body: "Steps: sleep the machine.\nThen wake it.",
    labels: ["ui"],
    assignees: [ANN],
  });
  const made = (await answer.json()) as { key: string; title: string };
  expect(made.title).toBe(title);

  // One POST of a JSON patch reached the tracker, with the four fields, and the tracker holds one more work item.
  const writes = writesSince(from);
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ method: "POST", authorized: true });
  expect(writes[0]?.path).toBe(`${WORK_ITEMS}/$Issue`);
  expect(azure.bodies.slice(bodiesFrom).filter((sent) => sent.method === "POST" && !isAzureWiqlRead(SCOPE, sent)).map((sent) => sent.body)).toEqual([
    [
      { op: "add", path: "/fields/System.Title", value: title },
      { op: "add", path: "/fields/System.Description", value: "Steps: sleep the machine.<br>Then wake it.<br><br>Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)" },
      { op: "add", path: "/fields/System.Tags", value: "ui" },
      { op: "add", path: "/fields/System.AssignedTo", value: ANN },
    ],
  ]);
  expect(azure.state.issues).toHaveLength(count + 1);
  expect(held(Number(made.key))).toMatchObject({ title, labels: ["ui"], assignee: ANN });

  // The dialog closes and the new work item's own page opens, showing what was created.
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(new RegExp(`#/issues/azure_devops/acme%2FOrbyn/${made.key}$`));
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts.locator(".iss-label")).toHaveText(["ui"]);
  await expect(facts.locator(".iss-person")).toContainText(ANN);
});
