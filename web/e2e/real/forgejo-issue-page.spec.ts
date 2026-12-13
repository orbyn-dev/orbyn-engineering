import { execFileSync } from "node:child_process";
import { expect, test, type Page, type Response } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startForgejoStandIn, type ForgejoIssueFixture, type ForgejoStandIn, type RecordedForgejoRequest } from "./forgejo-standin";

/**
 * R15, the Issues page driven in a browser against Forgejo, through a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in Forgejo
 * (`forgejo-standin.ts`) that the debug-only `ORBYN_E2E_TRACKER_ORIGIN_FORGEJO` override points the service at, with tokens kept in
 * memory (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The scope comes from the project's origin remote. No browser route is
 * mocked: every claim is read from the page, from the response of the service's own route the control called, and from what the
 * stand-in recorded and stores. The stand-in's field names and write answers stay UNVERIFIED against a real Forgejo or Codeberg.
 *
 * Covered, each as its own test on its own issue: the issue page (title, body, labels, assignee, comment), the label picker's real
 * candidates and one update of the whole set, the assignee picker likewise (logins), the State menu closing and reopening, the
 * description pencil, the comment box, the New issue dialog (tracker menu, title, description, a label, an assignee) and the
 * Template row's absence (Forgejo's template files are not read yet). Not covered: reactions on the page, a failing Forgejo, the
 * list page's filters and a real keychain.
 */

test.setTimeout(90_000);

const HOST = "https://forge.example.test";
const SCOPE = "acme/widgets";
const ROUTE = `#/issues/forgejo/${encodeURIComponent(SCOPE)}`;
const WINDOW = { width: 1500, height: 1000 };

/** One open issue per test, so no test reads what another one wrote. */
const issue = (number: number, topic: string): ForgejoIssueFixture => ({
  number,
  title: `Retry the queue (${topic})`,
  body: `Original body of ${topic}.`,
  state: "open",
  labels: [{ id: 1, name: "bug", color: "d73a4a" }],
  assignees: ["ada"],
  author: "grace",
  comments: [{ id: 100 + number, body: `Seen on staging (${topic}).`, user: "ada" }],
});

const ISSUES = [issue(1, "page"), issue(2, "labels"), issue(3, "assignees"), issue(4, "state"), issue(5, "description"), issue(6, "comment")];

let forgejo: ForgejoStandIn;
let service: Service;

test.beforeAll(async () => {
  forgejo = await startForgejoStandIn({ scope: SCOPE, issues: ISSUES });
  // builtUi: false: New issue is a write that needs the dev-preview person key, which a production build lacks without a desktop shell
  ({ service } = await startProject({
    issues: true,
    builtUi: false,
    env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: forgejo.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  // Forgejo's scope comes from the project's origin remote, which names the connection's host.
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: forgejo.token, scope: SCOPE });
  expect(row).toMatchObject({ tracker: "forgejo", connected: true });
});
test.afterAll(async () => {
  await service?.stop();
  await forgejo?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

const line = (request: RecordedForgejoRequest) => `${request.method} ${request.path.replace(`/api/v1/repos/${SCOPE}`, "")}`;
/** The non-GET requests the stand-in recorded after `from`, as `[line, body]`. */
const writesSince = (from: number) => forgejo.requests.slice(from).filter((request) => request.method !== "GET").map((request) => [line(request), request.body] as const);

const answered = (page: Page, method: string, path: string): Promise<Response> =>
  page.waitForResponse((response) => response.request().method() === method && new URL(response.url()).pathname === path);
/** Counts the page's own requests to one route from now on. */
function counter(page: Page, method: string, path: string): () => number {
  let count = 0;
  page.on("request", (request) => {
    if (request.method() === method && new URL(request.url()).pathname === path) count += 1;
  });
  return () => count;
}

async function openIssue(page: Page, key: number): Promise<void> {
  await page.goto(`${service.page}${ROUTE}/${key}`);
  await expect(page.getByRole("heading", { name: ISSUES.find((one) => one.number === key)?.title ?? "", exact: true })).toBeVisible({ timeout: 30_000 });
}

test("the issue page shows the stand-in's title, body, labels, assignee and comment", async ({ page }) => {
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  await openIssue(page, 1);
  await expect(page).toHaveURL(new RegExp(`#/issues/forgejo/${encodeURIComponent(SCOPE)}/1$`));
  await expect(page.locator(".page-sub")).toContainText("#1 · Forgejo · acme/widgets");
  await expect(page.locator(".iss-body").first()).toContainText("Original body of page.");
  await expect(page.getByText("Seen on staging (page).")).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts).toContainText("Forgejo");
  await expect(facts).toContainText("grace");
  await expect(facts.locator(".iss-label")).toHaveText(["bug"]);
  await expect(facts.locator(".iss-person")).toHaveCount(1);
  await expect(facts.locator(".iss-person")).toContainText("ada");
  await expect(page.getByRole("button", { name: "State: Open" })).toBeVisible();
});

test("the label picker reads the real candidates and applies the whole set in one update", async ({ page }) => {
  await openIssue(page, 2);
  const updates = counter(page, "POST", "/api/issues/item/update");
  const facts = page.getByRole("group", { name: "Facts" });
  const change = page.getByRole("button", { name: "Change labels" });
  await expect(change).toBeEnabled();
  const asked = answered(page, "GET", "/api/issues/candidates");
  await change.click();
  const candidates = await asked;
  expect(candidates.status()).toBe(200);
  expect(new URL(candidates.url()).searchParams.get("tracker")).toBe("forgejo");
  expect(new URL(candidates.url()).searchParams.get("scope")).toBe(SCOPE);
  const read = (await candidates.json()) as { labels: { name: string }[]; assignees: { login: string; id: string }[]; truncated: boolean };
  expect(read.labels.map((label) => label.name)).toEqual(["bug", "docs", "enhancement"]);
  // Forgejo addresses a person by login, so a candidate's id is the login.
  expect(read.assignees.map((who) => [who.login, who.id])).toEqual([["ada", "ada"], ["grace", "grace"], ["linus", "linus"]]);
  expect(read.truncated).toBe(false);

  const picker = page.getByRole("group", { name: "Change labels" });
  await expect(picker.getByRole("checkbox", { name: "bug" })).toBeChecked();
  await expect(picker.getByRole("checkbox", { name: "docs" })).not.toBeChecked();
  await picker.getByRole("checkbox", { name: "docs" }).check();
  const from = forgejo.requests.length;
  const written = answered(page, "POST", "/api/issues/item/update");
  await picker.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, key: "2", labels: ["bug", "docs"] });
  await expect(page.getByRole("group", { name: "Change labels" })).toHaveCount(0);
  await expect(facts.locator(".iss-label")).toHaveText(["bug", "docs"]);
  expect(updates()).toBe(1);
  // Forgejo writes labels by id, as the whole set, on their own endpoint: one PUT, no PATCH of the issue.
  expect(writesSince(from)).toEqual([["PUT /issues/2/labels", { labels: [1, 2] }]]);
  expect(forgejo.issue(2)?.labels.map((label) => label.name)).toEqual(["bug", "docs"]);
});

test("the assignee picker applies the whole set of logins in one update", async ({ page }) => {
  await openIssue(page, 3);
  const updates = counter(page, "POST", "/api/issues/item/update");
  const facts = page.getByRole("group", { name: "Facts" });
  const change = page.getByRole("button", { name: "Change assignees" });
  await expect(change).toBeEnabled();
  await change.click();
  const picker = page.getByRole("group", { name: "Change assignees" });
  await expect(picker.getByRole("checkbox", { name: "ada" })).toBeChecked();
  await expect(picker.getByRole("checkbox", { name: "grace" })).not.toBeChecked();
  await picker.getByRole("checkbox", { name: "grace" }).check();
  const from = forgejo.requests.length;
  const written = answered(page, "POST", "/api/issues/item/update");
  await picker.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, key: "3", assignees: ["ada", "grace"] });
  await expect(page.getByRole("group", { name: "Change assignees" })).toHaveCount(0);
  await expect(facts.locator(".iss-person")).toHaveCount(2);
  await expect(facts.locator(".iss-person", { hasText: "grace" })).toHaveCount(1);
  expect(updates()).toBe(1);
  expect(writesSince(from)).toEqual([["PATCH /issues/3", { assignees: ["ada", "grace"] }]]);
  expect(forgejo.issue(3)?.assignees).toEqual(["ada", "grace"]);
});

test("the State menu closes and reopens the issue, one write each way", async ({ page }) => {
  await openIssue(page, 4);
  const states = counter(page, "POST", "/api/issues/item/state");
  await page.getByRole("button", { name: "State: Open" }).click();
  const first = page.getByRole("menu", { name: "Change the state" });
  // Forgejo has two states and no close reason.
  await expect(first.getByRole("menuitem")).toHaveText(["Open", "Closed"]);
  await expect(first.getByRole("menuitem", { name: "Open" })).toHaveAttribute("aria-current", "true");
  let from = forgejo.requests.length;
  const closing = answered(page, "POST", "/api/issues/item/state");
  await first.getByRole("menuitem", { name: "Closed", exact: true }).click();
  const closed = await closing;
  expect(closed.status()).toBe(200);
  expect(closed.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, key: "4", state: "Closed" });
  await expect(page.getByRole("button", { name: "State: Closed" })).toBeVisible();
  expect(writesSince(from)).toEqual([["PATCH /issues/4", { state: "closed" }]]);
  expect(forgejo.issue(4)?.state).toBe("closed");

  from = forgejo.requests.length;
  await page.getByRole("button", { name: "State: Closed" }).click();
  const reopening = answered(page, "POST", "/api/issues/item/state");
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Open", exact: true }).click();
  const reopened = await reopening;
  expect(reopened.status()).toBe(200);
  expect(reopened.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, key: "4", state: "Open" });
  await expect(page.getByRole("button", { name: "State: Open" })).toBeVisible();
  expect(writesSince(from)).toEqual([["PATCH /issues/4", { state: "open" }]]);
  expect(forgejo.issue(4)?.state).toBe("open");
  expect(states()).toBe(2);
});

test("the description pencil saves one update", async ({ page }) => {
  await openIssue(page, 5);
  const updates = counter(page, "POST", "/api/issues/item/update");
  const pencil = page.getByRole("button", { name: "Edit description" });
  await expect(pencil).toBeEnabled();
  await pencil.click();
  const box = page.getByRole("textbox", { name: "Description" });
  await expect(box).toHaveValue("Original body of description.");
  const body = "Original body of description. Edited on the stand-in.";
  await box.fill(body);
  const from = forgejo.requests.length;
  const written = answered(page, "POST", "/api/issues/item/update");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, key: "5", body });
  await expect(page.getByRole("textbox", { name: "Description" })).toHaveCount(0);
  await expect(page.locator(".iss-body").first()).toContainText("Edited on the stand-in.");
  expect(updates()).toBe(1);
  expect(writesSince(from)).toEqual([["PATCH /issues/5", { body }]]);
  expect(forgejo.issue(5)?.body).toBe(body);
});

test("the comment box posts one comment", async ({ page }) => {
  await openIssue(page, 6);
  await expect(page.getByText("Seen on staging (comment).")).toBeVisible();
  const comments = counter(page, "POST", "/api/issues/item/comment");
  const form = page.getByRole("form", { name: "Comment" });
  const box = form.getByRole("textbox", { name: "Comment" });
  const body = "Checked against the Forgejo stand-in.";
  await box.fill(body);
  const from = forgejo.requests.length;
  const written = answered(page, "POST", "/api/issues/item/comment");
  await form.getByRole("button", { name: "Comment", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, key: "6", body });
  expect(await answer.json()).toMatchObject({ body, author: { login: "grace" } });
  await expect(box).toHaveValue("");
  await expect(page.getByText(body, { exact: true })).toBeVisible();
  expect(comments()).toBe(1);
  expect(writesSince(from)).toEqual([["POST /issues/6/comments", { body }]]);
  expect(forgejo.comments(6).map((row) => row.body)).toEqual(["Seen on staging (comment).", body]);
});

test("New issue: the tracker menu, title, description, a label and an assignee make one create and open the issue", async ({ page }) => {
  await page.goto(`${service.page}#/issues`);
  const templates = answered(page, "GET", "/api/issues/templates");
  await page.getByRole("button", { name: "New issue", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New issue" });
  await expect(dialog).toBeVisible();
  // The tracker is chosen in the dialog's own menu.
  await dialog.getByRole("button", { name: /^Tracker:/ }).click();
  await page.getByRole("menu", { name: "Tracker" }).getByRole("menuitem", { name: "Forgejo · acme/widgets" }).click();
  await expect(dialog.getByRole("button", { name: "Tracker: Forgejo · acme/widgets" })).toBeVisible();
  // Forgejo's template files are not read, so no Template row is drawn once the read has answered.
  expect((await templates).status()).toBe(200);
  await expect(dialog.getByRole("button", { name: /^Template:/ })).toHaveCount(0);

  const title = "The queue loses a job on restart";
  const body = "Steps: restart the worker while a job is running.";
  await dialog.getByRole("textbox", { name: "Title" }).fill(title);
  await dialog.getByRole("textbox", { name: "Description" }).fill(body);
  await dialog.getByRole("button", { name: "Choose labels" }).click();
  const labels = dialog.getByRole("group", { name: "Choose labels", exact: true });
  await labels.getByRole("checkbox", { name: "docs" }).check();
  await labels.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("group", { name: "Labels", exact: true }).locator(".iss-label")).toHaveText(["docs"]);
  await dialog.getByRole("button", { name: "Choose assignees" }).click();
  const people = dialog.getByRole("group", { name: "Choose assignees", exact: true });
  await people.getByRole("checkbox", { name: "grace" }).check();
  await people.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("group", { name: "Assignees", exact: true }).locator(".iss-person")).toHaveText([/grace$/]);

  const creates = counter(page, "POST", "/api/issues/item/create");
  const from = forgejo.requests.length;
  const written = answered(page, "POST", "/api/issues/item/create");
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: SCOPE, title, body, labels: ["docs"], assignees: ["grace"] });
  const made = (await answer.json()) as { key: string };
  expect(creates()).toBe(1);
  // Forgejo takes labels by id and assignees by login.
  const postedBody = `${body}\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)`;
  expect(writesSince(from)).toEqual([["POST /issues", { title, body: postedBody, labels: [2], assignees: ["grace"] }]]);
  expect(forgejo.issue(Number(made.key))).toMatchObject({ title, body: postedBody, state: "open", assignees: ["grace"] });

  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(new RegExp(`#/issues/forgejo/${encodeURIComponent(SCOPE)}/${made.key}$`));
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  await expect(page.getByRole("group", { name: "Facts" }).locator(".iss-label")).toHaveText(["docs"]);
});
