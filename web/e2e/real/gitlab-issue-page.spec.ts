import { execFileSync } from "node:child_process";
import { expect, test, type Page, type Response } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startGitLabStandIn, type GitLabIssueFixture, type GitLabStandIn, type RecordedGitLabRequest } from "./gitlab-standin";

/**
 * R15, the Issues page driven in a browser against GitLab, through a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in GitLab
 * (`gitlab-standin.ts`) that the debug-only `ORBYN_E2E_TRACKER_ORIGIN_GITLAB` override points the service at, with tokens kept in
 * memory (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The scope comes from the project's origin remote. No browser route is
 * mocked: every claim is read from the page, from the response of the service's own route the control called, and from what the
 * stand-in recorded and stores. The stand-in's field names and write answers stay UNVERIFIED against a real GitLab.
 *
 * Covered, each as its own test on its own issue: the issue page (title, body, labels, assignee, comment), the label picker's real
 * candidates and one update of the whole set (comma-joined), the assignee picker (numeric member ids), the State menu closing and
 * reopening (`state_event`, no close reason), the description pencil, the comment box, the New issue dialog (tracker menu, title,
 * description, a label, an assignee) and the Template row's absence (the stand-in serves no template files). Not covered: reactions
 * on the page, a failing GitLab, the list page's filters and a real keychain.
 */

test.setTimeout(90_000);

const HOST = "https://gitlab.example.test";
const SCOPE = "acme/widgets";
const ROUTE = `#/issues/gitlab/${encodeURIComponent(SCOPE)}`;
const WINDOW = { width: 1500, height: 1000 };

/** One open issue per test, so no test reads what another one wrote. */
const issue = (iid: number, topic: string): GitLabIssueFixture => ({
  iid,
  title: `Retry the queue (${topic})`,
  description: `Original body of ${topic}.`,
  state: "opened",
  labels: ["bug"],
  assignees: [11],
  author: "grace",
  notes: [{ id: 100 + iid, body: `Seen on staging (${topic}).`, user: "ada" }],
});

const ISSUES = [issue(1, "page"), issue(2, "labels"), issue(3, "assignees"), issue(4, "state"), issue(5, "description"), issue(6, "comment")];

let gitlab: GitLabStandIn;
let service: Service;

test.beforeAll(async () => {
  gitlab = await startGitLabStandIn({ scope: SCOPE, issues: ISSUES });
  // builtUi: false: New issue is a write that needs the dev-preview person key, which a production build lacks without a desktop shell
  ({ service } = await startProject({
    issues: true,
    builtUi: false,
    env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  // The project's own remote names the connection's host and the scope; the connection stores no scope of its own.
  execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`]);
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/gitlab/connect", { host: HOST, token: gitlab.token, scope: SCOPE });
  expect(row).toMatchObject({ tracker: "gitlab", connected: true });
});
test.afterAll(async () => {
  await service?.stop();
  await gitlab?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

const line = (request: RecordedGitLabRequest) => `${request.method} ${request.path.replace(gitlab.prefix, "")}`;
/** The non-GET requests the stand-in recorded after `from`, as `[line, body]`. */
const writesSince = (from: number) => gitlab.requests.slice(from).filter((request) => request.method !== "GET").map((request) => [line(request), request.body] as const);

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
  await expect(page.getByRole("heading", { name: ISSUES.find((one) => one.iid === key)?.title ?? "", exact: true })).toBeVisible({ timeout: 30_000 });
}

test("the issue page shows the stand-in's title, body, labels, assignee and comment", async ({ page }) => {
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  await openIssue(page, 1);
  await expect(page).toHaveURL(new RegExp(`#/issues/gitlab/${encodeURIComponent(SCOPE)}/1$`));
  await expect(page.locator(".page-sub")).toContainText("#1 · GitLab · acme/widgets");
  await expect(page.locator(".iss-body").first()).toContainText("Original body of page.");
  await expect(page.getByText("Seen on staging (page).")).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts).toContainText("GitLab");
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
  expect(new URL(candidates.url()).searchParams.get("tracker")).toBe("gitlab");
  expect(new URL(candidates.url()).searchParams.get("scope")).toBe(SCOPE);
  const read = (await candidates.json()) as { labels: { name: string }[]; assignees: { login: string; id: string }[]; truncated: boolean };
  expect(read.labels.map((label) => label.name)).toEqual(["bug", "docs", "enhancement"]);
  // GitLab addresses a person by the numeric member id, sent as text.
  expect(read.assignees.map((who) => [who.login, who.id])).toEqual([["ada", "11"], ["grace", "12"], ["linus", "13"]]);
  expect(read.truncated).toBe(false);

  const picker = page.getByRole("group", { name: "Change labels" });
  await expect(picker.getByRole("checkbox", { name: "bug" })).toBeChecked();
  await expect(picker.getByRole("checkbox", { name: "docs" })).not.toBeChecked();
  await picker.getByRole("checkbox", { name: "docs" }).check();
  const from = gitlab.requests.length;
  const written = answered(page, "POST", "/api/issues/item/update");
  await picker.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, key: "2", labels: ["bug", "docs"] });
  await expect(page.getByRole("group", { name: "Change labels" })).toHaveCount(0);
  await expect(facts.locator(".iss-label")).toHaveText(["bug", "docs"]);
  expect(updates()).toBe(1);
  // GitLab takes the whole label set as one comma-joined value in one PUT of the issue.
  expect(writesSince(from)).toEqual([["PUT /issues/2", { labels: "bug,docs" }]]);
  expect(gitlab.issue(2)?.labels).toEqual(["bug", "docs"]);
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
  const from = gitlab.requests.length;
  const written = answered(page, "POST", "/api/issues/item/update");
  await picker.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, key: "3", assignees: ["11", "12"] });
  await expect(page.getByRole("group", { name: "Change assignees" })).toHaveCount(0);
  await expect(facts.locator(".iss-person")).toHaveCount(2);
  await expect(facts.locator(".iss-person", { hasText: "grace" })).toHaveCount(1);
  expect(updates()).toBe(1);
  expect(writesSince(from)).toEqual([["PUT /issues/3", { assignee_ids: [11, 12] }]]);
  expect(gitlab.issue(3)?.assignees).toEqual([11, 12]);
});

test("the State menu closes and reopens the issue, one write each way", async ({ page }) => {
  await openIssue(page, 4);
  const states = counter(page, "POST", "/api/issues/item/state");
  await page.getByRole("button", { name: "State: Open" }).click();
  const first = page.getByRole("menu", { name: "Change the state" });
  // GitLab has two states and no close reason.
  await expect(first.getByRole("menuitem")).toHaveText(["Open", "Closed"]);
  await expect(first.getByRole("menuitem", { name: "Open" })).toHaveAttribute("aria-current", "true");
  let from = gitlab.requests.length;
  const closing = answered(page, "POST", "/api/issues/item/state");
  await first.getByRole("menuitem", { name: "Closed", exact: true }).click();
  const closed = await closing;
  expect(closed.status()).toBe(200);
  expect(closed.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, key: "4", state: "Closed" });
  await expect(page.getByRole("button", { name: "State: Closed" })).toBeVisible();
  expect(writesSince(from)).toEqual([["PUT /issues/4", { state_event: "close" }]]);
  expect(gitlab.issue(4)?.state).toBe("closed");

  from = gitlab.requests.length;
  await page.getByRole("button", { name: "State: Closed" }).click();
  const reopening = answered(page, "POST", "/api/issues/item/state");
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Open", exact: true }).click();
  const reopened = await reopening;
  expect(reopened.status()).toBe(200);
  expect(reopened.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, key: "4", state: "Open" });
  await expect(page.getByRole("button", { name: "State: Open" })).toBeVisible();
  expect(writesSince(from)).toEqual([["PUT /issues/4", { state_event: "reopen" }]]);
  expect(gitlab.issue(4)?.state).toBe("opened");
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
  const from = gitlab.requests.length;
  const written = answered(page, "POST", "/api/issues/item/update");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, key: "5", body });
  await expect(page.getByRole("textbox", { name: "Description" })).toHaveCount(0);
  await expect(page.locator(".iss-body").first()).toContainText("Edited on the stand-in.");
  expect(updates()).toBe(1);
  expect(writesSince(from)).toEqual([["PUT /issues/5", { description: body }]]);
  expect(gitlab.issue(5)?.description).toBe(body);
});

test("the comment box posts one comment", async ({ page }) => {
  await openIssue(page, 6);
  await expect(page.getByText("Seen on staging (comment).")).toBeVisible();
  const comments = counter(page, "POST", "/api/issues/item/comment");
  const form = page.getByRole("form", { name: "Comment" });
  const box = form.getByRole("textbox", { name: "Comment" });
  const body = "Checked against the GitLab stand-in.";
  await box.fill(body);
  const from = gitlab.requests.length;
  const written = answered(page, "POST", "/api/issues/item/comment");
  await form.getByRole("button", { name: "Comment", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, key: "6", body });
  expect(await answer.json()).toMatchObject({ body, author: { login: "ada" } });
  await expect(box).toHaveValue("");
  await expect(page.getByText(body, { exact: true })).toBeVisible();
  expect(comments()).toBe(1);
  expect(writesSince(from)).toEqual([["POST /issues/6/notes", { body }]]);
  expect((gitlab.issue(6)?.notes ?? []).map((row) => row.body)).toEqual(["Seen on staging (comment).", body]);
});

test("New issue: the tracker menu, title, description, a label and an assignee make one create and open the issue", async ({ page }) => {
  await page.goto(`${service.page}#/issues`);
  const templates = answered(page, "GET", "/api/issues/templates");
  await page.getByRole("button", { name: "New issue", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New issue" });
  await expect(dialog).toBeVisible();
  // The tracker is chosen in the dialog's own menu.
  await dialog.getByRole("button", { name: /^Tracker:/ }).click();
  await page.getByRole("menu", { name: "Tracker" }).getByRole("menuitem", { name: "GitLab · acme/widgets" }).click();
  await expect(dialog.getByRole("button", { name: "Tracker: GitLab · acme/widgets" })).toBeVisible();
  // The stand-in serves no issue templates, so no Template row is drawn once the read has answered.
  await templates;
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
  const from = gitlab.requests.length;
  const written = answered(page, "POST", "/api/issues/item/create");
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: SCOPE, title, body, labels: ["docs"], assignees: ["12"] });
  const made = (await answer.json()) as { key: string };
  expect(creates()).toBe(1);
  // GitLab takes the description, the labels comma-joined and the assignees as numeric ids.
  const description = `${body}\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)`;
  expect(writesSince(from)).toEqual([["POST /issues", { title, description, labels: "docs", assignee_ids: [12] }]]);
  expect(gitlab.issue(Number(made.key))).toMatchObject({ title, description, state: "opened", labels: ["docs"], assignees: [12] });

  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(new RegExp(`#/issues/gitlab/${encodeURIComponent(SCOPE)}/${made.key}$`));
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  await expect(page.getByRole("group", { name: "Facts" }).locator(".iss-label")).toHaveText(["docs"]);
});
