import { randomUUID } from "node:crypto";
import { expect, test, type Page, type Response } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startForgejoStandIn, type ForgejoIssueFixture, type ForgejoStandIn } from "./forgejo-standin";
import { startGitLabStandIn, type GitLabIssueFixture, type GitLabStandIn } from "./gitlab-standin";
import {
  AZURE_STANDIN_TOKEN,
  LINEAR_STANDIN_TOKEN,
  startAzureStandIn,
  startLinearStandIn,
  type AzureIssueFixture,
  type AzureStandIn,
  type LinearIssueFixture,
  type LinearStandIn,
} from "./tracker-standin";

/**
 * F68 & #2396: non-GitHub issue-page UI writes and Forgejo markdown issue templates in a real Chromium browser against
 * a real `orbynd` (`ORBYN_ISSUES=1`) and the four non-GitHub stand-in servers (Forgejo, GitLab, Linear, Azure DevOps)
 * pointed at by `ORBYN_E2E_TRACKER_ORIGIN_*` with `ORBYN_E2E_MEMORY_CREDENTIALS=1`. Zero route mocks (`page.route` is
 * never used): every write goes through the real UI controls, real `orbynd` HTTP routes, and real tracker clients.
 *
 * Covered:
 * - #2396 Forgejo markdown templates: `.forgejo/issue_template/*.md` (skipping `.yml` forms and `config.yml`, no template
 *   labels merged into create), `.gitea/issue_template/*.md` fallback with the overwrite-draft confirmation (`Keep my text`
 *   and `Replace`), and the absent Template row when no template folder exists;
 * - Issue-page `Edit title` pencil across Forgejo, GitLab, Linear, and Azure DevOps (title-only updates preserving other fields);
 * - Issue-page `Add reaction` bar across Forgejo, GitLab, Linear, and Azure DevOps (comment-only 400 refusal + toast);
 * - Issue-page `Edit description`, `Comment`, and `State` close/reopen or workflow transition across all four trackers.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 1000 };

const FORGEJO_HOST = "https://forge.example.test";
const FORGEJO_SCOPE = "acme/forgejo-widgets";
const GITLAB_HOST = "https://gitlab.example.test";
const GITLAB_SCOPE = "acme/gitlab-widgets";
const LINEAR_SCOPE = "ENG";
const AZURE_HOST = "https://dev.azure.com";
const AZURE_SCOPE = "acme/Orbyn";

const LINEAR_ANN = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const AZURE_ANN = "ann@example.test";
const STAMP = "2026-11-10T00:00:00Z";

const FORGEJO_ISSUES: ForgejoIssueFixture[] = [
  {
    number: 1,
    title: "Forgejo title target",
    body: "Forgejo body kept.",
    state: "open",
    labels: [{ id: 1, name: "bug", color: "d73a4a" }],
    assignees: ["ada"],
    author: "grace",
    comments: [],
  },
  {
    number: 2,
    title: "Forgejo react target",
    body: "React to this Forgejo issue.",
    state: "open",
    labels: [],
    assignees: [],
    author: "grace",
    comments: [],
  },
  {
    number: 3,
    title: "Forgejo lifecycle target",
    body: "Initial Forgejo description.",
    state: "open",
    labels: [],
    assignees: ["ada"],
    author: "grace",
    comments: [],
  },
];

const GITLAB_ISSUES: GitLabIssueFixture[] = [
  {
    iid: 1,
    title: "GitLab title target",
    description: "GitLab body kept.",
    state: "opened",
    labels: ["bug"],
    assignees: [11],
    author: "grace",
    notes: [],
  },
  {
    iid: 2,
    title: "GitLab react target",
    description: "React to this GitLab issue.",
    state: "opened",
    labels: [],
    assignees: [],
    author: "grace",
    notes: [],
  },
  {
    iid: 3,
    title: "GitLab lifecycle target",
    description: "Initial GitLab description.",
    state: "opened",
    labels: ["docs"],
    assignees: [11],
    author: "grace",
    notes: [],
  },
];

let service: Service;
let forgejo: ForgejoStandIn;
let gitlab: GitLabStandIn;
let linear: LinearStandIn;
let azure: AzureStandIn;
let counter = 0;

const unique = (prefix: string) => `${prefix} ${Date.now().toString(36)}-${++counter}`;

const isRoute = (method: string, path: string) => (response: Response) =>
  response.request().method() === method && new URL(response.url()).pathname === path;

function countRequests(page: Page, method: string, path: string): () => number {
  let seen = 0;
  page.on("request", (request) => {
    if (request.method() === method && new URL(request.url()).pathname === path) seen += 1;
  });
  return () => seen;
}

function seedLinear(options: { title?: string; body?: string; state?: string } = {}): LinearIssueFixture {
  const next = linear.state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
  const issue: LinearIssueFixture = {
    id: randomUUID(),
    key: `${LINEAR_SCOPE}-${next}`,
    title: options.title ?? unique("Linear target"),
    body: options.body ?? "Initial Linear description.",
    state: options.state ?? "In Progress",
    labels: ["ui"],
    assignee: LINEAR_ANN,
    author: LINEAR_ANN,
    createdAt: STAMP,
    updatedAt: STAMP,
    comments: [],
    reactions: [],
  };
  linear.state.issues.push(issue);
  return issue;
}

function seedAzure(options: { title?: string; body?: string; state?: string } = {}): AzureIssueFixture {
  const id = azure.state.issues.reduce((max, issue) => Math.max(max, issue.id), 0) + 1;
  const issue: AzureIssueFixture = {
    id,
    title: options.title ?? unique("Azure target"),
    body: options.body ?? "<p>Initial Azure description.</p>",
    state: options.state ?? "Active",
    workItemType: "Bug",
    labels: ["bug"],
    assignee: AZURE_ANN,
    author: AZURE_ANN,
    createdAt: STAMP,
    updatedAt: STAMP,
    comments: [],
  };
  azure.state.issues.push(issue);
  return issue;
}

async function openIssue(page: Page, tracker: string, scope: string, key: string | number, heading: string): Promise<void> {
  await page.goto(`${service.page}#/issues/${tracker}/${encodeURIComponent(scope)}/${encodeURIComponent(String(key))}`);
  await expect(page.getByRole("heading", { name: heading, exact: true })).toBeVisible({ timeout: 30_000 });
}

async function openForgejoNewIssueDialog(page: Page) {
  const templatesReady = page.waitForResponse(
    (response) =>
      response.request().method() === "GET" &&
      new URL(response.url()).pathname === "/api/issues/templates" &&
      new URL(response.url()).searchParams.get("tracker") === "forgejo",
  );
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("button", { name: "New issue", exact: true })).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: "New issue", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New issue" });
  await expect(dialog).toBeVisible();
  const trackerBtn = dialog.getByRole("button", { name: /^Tracker:/ });
  const current = await trackerBtn.getAttribute("aria-label");
  if (current !== `Tracker: Forgejo · ${FORGEJO_SCOPE}`) {
    await trackerBtn.click();
    await page.getByRole("menu", { name: "Tracker" }).getByRole("menuitem", { name: `Forgejo · ${FORGEJO_SCOPE}`, exact: true }).click();
    await expect(dialog.getByRole("button", { name: `Tracker: Forgejo · ${FORGEJO_SCOPE}` })).toBeVisible();
  }
  const templatesAnswer = await templatesReady;
  expect(templatesAnswer.status()).toBe(200);
  return dialog;
}

test.beforeAll(async () => {
  forgejo = await startForgejoStandIn({ scope: FORGEJO_SCOPE, issues: FORGEJO_ISSUES });
  gitlab = await startGitLabStandIn({ scope: GITLAB_SCOPE, issues: GITLAB_ISSUES });
  linear = await startLinearStandIn();
  azure = await startAzureStandIn();

  // builtUi: false: New issue and Add reaction are Person-class writes requiring the dev-preview person key without a desktop shell.
  ({ service } = await startProject({
    issues: true,
    builtUi: false,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: forgejo.origin,
      ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin,
      ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin,
      ORBYN_E2E_TRACKER_ORIGIN_AZURE: azure.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));

  expect(await service.api("POST", "/api/issues/trackers/forgejo/connect", { host: FORGEJO_HOST, token: forgejo.token, scope: FORGEJO_SCOPE })).toMatchObject({
    tracker: "forgejo",
    connected: true,
    scope: FORGEJO_SCOPE,
  });
  expect(await service.api("POST", "/api/issues/trackers/gitlab/connect", { host: GITLAB_HOST, token: gitlab.token, scope: GITLAB_SCOPE })).toMatchObject({
    tracker: "gitlab",
    connected: true,
    scope: GITLAB_SCOPE,
  });
  expect(await service.api("POST", "/api/issues/trackers/linear/connect", { scope: LINEAR_SCOPE, token: LINEAR_STANDIN_TOKEN })).toMatchObject({
    tracker: "linear",
    connected: true,
    scope: LINEAR_SCOPE,
  });
  expect(await service.api("POST", "/api/issues/trackers/azure_devops/connect", { host: AZURE_HOST, scope: AZURE_SCOPE, token: AZURE_STANDIN_TOKEN })).toMatchObject({
    tracker: "azure_devops",
    connected: true,
    scope: AZURE_SCOPE,
  });
});

test.afterAll(async () => {
  await service?.stop();
  await forgejo?.stop();
  await gitlab?.stop();
  await linear?.stop();
  await azure?.stop();
});

test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

test("#2396 Forgejo .forgejo/issue_template/*.md loads markdown templates, skips .yml forms, and creates an issue without merging labels", async ({ page }) => {
  forgejo.setTemplates([
    {
      folder: ".forgejo/issue_template",
      name: "bug_report.md",
      content: "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug, docs'\n---\n\n**Steps to reproduce**\n1. Start the worker\n",
    },
    {
      folder: ".forgejo/issue_template",
      name: "form.yml",
      content: "name: YAML form\ndescription: Must be skipped\n",
    },
    {
      folder: ".forgejo/issue_template",
      name: "config.yml",
      content: "blank_issues_enabled: false\n",
    },
  ]);

  const from = forgejo.requests.length;
  const dialog = await openForgejoNewIssueDialog(page);

  await dialog.getByRole("button", { name: "Template: Blank" }).click();
  const menu = page.getByRole("menu", { name: "Template" });
  await expect(menu.getByRole("menuitem")).toHaveCount(2);
  await expect(menu.getByText("Something is broken")).toBeVisible();
  await expect(menu.getByText(/YAML form|form\.yml|config\.yml/)).toHaveCount(0);

  await menu.getByRole("menuitem", { name: "Bug report" }).click();
  const description = dialog.getByRole("textbox", { name: "Description" });
  await expect(description).toHaveValue(/\*\*Steps to reproduce\*\*\n1\. Start the worker/);

  const title = unique("Forgejo template crash");
  await dialog.getByRole("textbox", { name: "Title" }).fill(title);

  const creates = countRequests(page, "POST", "/api/issues/item/create");
  const written = page.waitForResponse(isRoute("POST", "/api/issues/item/create"));
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(creates()).toBe(1);
  expect(answer.request().postDataJSON()).toMatchObject({
    tracker: "forgejo",
    scope: FORGEJO_SCOPE,
    title,
    template: "bug_report.md",
  });
  expect(answer.request().postDataJSON().labels ?? []).toEqual([]);

  const made = (await answer.json()) as { key: string };
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(new RegExp(`#/issues/forgejo/${encodeURIComponent(FORGEJO_SCOPE)}/${made.key}$`));
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  await expect(page.locator(".iss-body").first()).toContainText("Steps to reproduce");
  await expect(page.getByRole("group", { name: "Facts" }).locator(".iss-label")).toHaveCount(0);

  const recorded = forgejo.requests.slice(from);
  const paths = recorded.map((request) => `${request.method} ${request.path.replace(`/api/v1/repos/${FORGEJO_SCOPE}`, "")}`);
  expect(paths).toContain("GET /contents/.forgejo/issue_template");
  expect(paths).toContain("GET /contents/.forgejo/issue_template/bug_report.md");
  expect(paths.some((entry) => entry.includes("form.yml") || entry.includes("config.yml"))).toBe(false);
  expect(recorded.filter((request) => request.method === "POST").map((request) => request.path.replace(`/api/v1/repos/${FORGEJO_SCOPE}`, ""))).toEqual(["/issues"]);
  expect(forgejo.issue(Number(made.key))).toMatchObject({ title, labels: [], state: "open" });
  expect(forgejo.issue(Number(made.key))?.body).toContain("Steps to reproduce");
});

test("#2396 Forgejo .gitea/issue_template/*.md fallback asks before replacing user text, and no folder hides Template", async ({ page }) => {
  forgejo.setTemplates([
    {
      folder: ".gitea/issue_template",
      name: "feature_request.md",
      content: "---\nname: Feature request\nabout: Suggest an improvement\n---\n\n**Problem**\nDescribe it.\n",
    },
  ]);

  const dialog = await openForgejoNewIssueDialog(page);
  const description = dialog.getByRole("textbox", { name: "Description" });
  await description.fill("My handwritten notes.");

  await dialog.getByRole("button", { name: "Template: Blank" }).click();
  await page.getByRole("menu", { name: "Template" }).getByRole("menuitem", { name: "Feature request" }).click();

  const prompt = dialog.getByRole("alert");
  await expect(prompt).toContainText("Replace what you wrote with “Feature request”?");
  await dialog.getByRole("button", { name: "Keep my text" }).click();
  await expect(description).toHaveValue("My handwritten notes.");

  await dialog.getByRole("button", { name: "Template: Feature request" }).click();
  await page.getByRole("menu", { name: "Template" }).getByRole("menuitem", { name: "Blank" }).click();
  await dialog.getByRole("button", { name: "Template: Blank" }).click();
  await page.getByRole("menu", { name: "Template" }).getByRole("menuitem", { name: "Feature request" }).click();
  await dialog.getByRole("button", { name: "Replace", exact: true }).click();
  await expect(description).toHaveValue(/\*\*Problem\*\*\nDescribe it\./);

  const title = unique("Gitea template fallback");
  await dialog.getByRole("textbox", { name: "Title" }).fill(title);
  const written = page.waitForResponse(isRoute("POST", "/api/issues/item/create"));
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toMatchObject({ tracker: "forgejo", scope: FORGEJO_SCOPE, title, template: "feature_request.md" });
  const made = (await answer.json()) as { key: string };
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  expect(forgejo.issue(Number(made.key))?.body).toContain("Describe it.");

  // Once no template folder exists, the Template row is absent.
  forgejo.setTemplates([]);
  const cleanDialog = await openForgejoNewIssueDialog(page);
  await expect(cleanDialog.getByRole("textbox", { name: "Title" })).toBeVisible();
  await expect(cleanDialog.getByRole("button", { name: /^Template:/ })).toHaveCount(0);
});

test("Edit title pencil saves a title-only update across Forgejo, GitLab, Linear, and Azure DevOps", async ({ page }) => {
  // Forgejo
  await openIssue(page, "forgejo", FORGEJO_SCOPE, 1, "Forgejo title target");
  const forgejoFrom = forgejo.requests.length;
  await page.getByRole("button", { name: "Edit title" }).click();
  await page.getByRole("textbox", { name: "Title", exact: true }).fill("Forgejo title updated");
  const forgejoSaved = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const forgejoResp = await forgejoSaved;
  expect(forgejoResp.status()).toBe(200);
  expect(forgejoResp.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: FORGEJO_SCOPE, key: "1", title: "Forgejo title updated" });
  await expect(page.getByRole("heading", { name: "Forgejo title updated", exact: true })).toBeVisible();
  expect(forgejo.requests.slice(forgejoFrom).filter((r) => r.method !== "GET").map((r) => [r.method, r.body])).toEqual([
    ["PATCH", { title: "Forgejo title updated" }],
  ]);
  expect(forgejo.issue(1)).toMatchObject({ title: "Forgejo title updated", body: "Forgejo body kept.", assignees: ["ada"] });

  // GitLab
  await openIssue(page, "gitlab", GITLAB_SCOPE, 1, "GitLab title target");
  const gitlabFrom = gitlab.requests.length;
  await page.getByRole("button", { name: "Edit title" }).click();
  await page.getByRole("textbox", { name: "Title", exact: true }).fill("GitLab title updated");
  const gitlabSaved = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const gitlabResp = await gitlabSaved;
  expect(gitlabResp.status()).toBe(200);
  expect(gitlabResp.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: GITLAB_SCOPE, key: "1", title: "GitLab title updated" });
  await expect(page.getByRole("heading", { name: "GitLab title updated", exact: true })).toBeVisible();
  expect(gitlab.requests.slice(gitlabFrom).filter((r) => r.method !== "GET").map((r) => [r.method, r.body])).toEqual([
    ["PUT", { title: "GitLab title updated" }],
  ]);
  expect(gitlab.issue(1)).toMatchObject({ title: "GitLab title updated", description: "GitLab body kept.", labels: ["bug"] });

  // Linear
  const linearIssue = seedLinear({ title: unique("Linear title target") });
  await openIssue(page, "linear", LINEAR_SCOPE, linearIssue.key, linearIssue.title);
  const linearFrom = linear.requests.length;
  const nextLinearTitle = unique("Linear title updated");
  await page.getByRole("button", { name: "Edit title" }).click();
  await page.getByRole("textbox", { name: "Title", exact: true }).fill(nextLinearTitle);
  const linearSaved = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const linearResp = await linearSaved;
  expect(linearResp.status()).toBe(200);
  expect(linearResp.request().postDataJSON()).toEqual({ tracker: "linear", scope: LINEAR_SCOPE, key: linearIssue.key, title: nextLinearTitle });
  await expect(page.getByRole("heading", { name: nextLinearTitle, exact: true })).toBeVisible();
  const linearUpdates = linear.requests.slice(linearFrom).filter((r) => r.operation === "OrbynIssueUpdate");
  expect(linearUpdates).toHaveLength(1);
  expect(linearUpdates[0]?.variables).toEqual({ id: linearIssue.id, input: { title: nextLinearTitle } });
  expect(linearIssue.title).toBe(nextLinearTitle);

  // Azure DevOps
  const azureIssue = seedAzure({ title: unique("Azure title target") });
  await openIssue(page, "azure_devops", AZURE_SCOPE, azureIssue.id, azureIssue.title);
  const azureBodiesFrom = azure.bodies.length;
  const nextAzureTitle = unique("Azure title updated");
  await page.getByRole("button", { name: "Edit title" }).click();
  await page.getByRole("textbox", { name: "Title", exact: true }).fill(nextAzureTitle);
  const azureSaved = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const azureResp = await azureSaved;
  expect(azureResp.status()).toBe(200);
  expect(azureResp.request().postDataJSON()).toEqual({ tracker: "azure_devops", scope: AZURE_SCOPE, key: String(azureIssue.id), title: nextAzureTitle });
  await expect(page.getByRole("heading", { name: nextAzureTitle, exact: true })).toBeVisible();
  expect(azure.bodies.slice(azureBodiesFrom).filter((b) => b.method === "PATCH").map((b) => b.body)).toEqual([
    [{ op: "add", path: "/fields/System.Title", value: nextAzureTitle }],
  ]);
  expect(azureIssue.title).toBe(nextAzureTitle);
});

test("Reaction bar adds reactions on Forgejo, GitLab, and Linear, and refuses work-item reactions on Azure DevOps without writing", async ({ page }) => {
  // Forgejo
  await openIssue(page, "forgejo", FORGEJO_SCOPE, 2, "Forgejo react target");
  const forgejoBar = page.getByRole("group", { name: "Reactions" });
  await forgejoBar.getByRole("button", { name: "Add reaction" }).click();
  const forgejoReacted = page.waitForResponse(isRoute("POST", "/api/issues/item/react"));
  await page.getByRole("menu", { name: "Add reaction" }).getByRole("menuitem", { name: "Heart" }).click();
  const forgejoAnswer = await forgejoReacted;
  expect(forgejoAnswer.status()).toBe(200);
  expect(forgejoAnswer.request().postDataJSON()).toEqual({ tracker: "forgejo", scope: FORGEJO_SCOPE, key: "2", reaction: "heart", on: true });
  await expect(forgejoBar.locator(".iss-react-chip")).toHaveText(["Heart1"]);
  expect(forgejo.reactions("issue", 2)).toEqual([{ login: "grace", content: "heart" }]);

  // GitLab
  await openIssue(page, "gitlab", GITLAB_SCOPE, 2, "GitLab react target");
  const gitlabBar = page.getByRole("group", { name: "Reactions" });
  await gitlabBar.getByRole("button", { name: "Add reaction" }).click();
  const gitlabReacted = page.waitForResponse(isRoute("POST", "/api/issues/item/react"));
  await page.getByRole("menu", { name: "Add reaction" }).getByRole("menuitem", { name: "Thumbs up" }).click();
  const gitlabAnswer = await gitlabReacted;
  expect(gitlabAnswer.status()).toBe(200);
  expect(gitlabAnswer.request().postDataJSON()).toEqual({ tracker: "gitlab", scope: GITLAB_SCOPE, key: "2", reaction: "thumbs_up", on: true });
  await expect(gitlabBar.locator(".iss-react-chip")).toHaveText(["Thumbs up1"]);
  expect(gitlab.awards(2)).toEqual([{ iid: 2, name: "thumbsup", user: "ada" }]);

  // Linear
  const linearIssue = seedLinear({ title: unique("Linear react target") });
  await openIssue(page, "linear", LINEAR_SCOPE, linearIssue.key, linearIssue.title);
  const linearBar = page.getByRole("group", { name: "Reactions" });
  const linearFrom = linear.requests.length;
  await linearBar.getByRole("button", { name: "Add reaction" }).click();
  const linearReacted = page.waitForResponse(isRoute("POST", "/api/issues/item/react"));
  await page.getByRole("menu", { name: "Add reaction" }).getByRole("menuitem", { name: "Heart" }).click();
  const linearAnswer = await linearReacted;
  expect(linearAnswer.status()).toBe(200);
  expect(linearAnswer.request().postDataJSON()).toEqual({ tracker: "linear", scope: LINEAR_SCOPE, key: linearIssue.key, reaction: "heart", on: true });
  await expect(linearBar.locator(".iss-react-chip")).toHaveText(["❤️1"]);
  const linearMutations = linear.requests.slice(linearFrom).filter((r) => r.operation === "OrbynReactionCreate");
  expect(linearMutations).toHaveLength(1);
  expect(linearMutations[0]?.variables).toEqual({ input: { issueId: linearIssue.id, emoji: "❤️" } });

  // Azure DevOps (reactions on work items themselves are refused 400 before hitting the tracker)
  const azureIssue = seedAzure({ title: unique("Azure react target") });
  await openIssue(page, "azure_devops", AZURE_SCOPE, azureIssue.id, azureIssue.title);
  const azureBar = page.getByRole("group", { name: "Reactions" });
  const azureFrom = azure.requests.length;
  await azureBar.getByRole("button", { name: "Add reaction" }).click();
  const azureReacted = page.waitForResponse(isRoute("POST", "/api/issues/item/react"));
  await page.getByRole("menu", { name: "Add reaction" }).getByRole("menuitem", { name: "Thumbs up" }).click();
  const azureAnswer = await azureReacted;
  expect(azureAnswer.status()).toBe(400);
  expect(azure.requests.slice(azureFrom).filter((r) => r.method !== "GET")).toEqual([]);
  await expect(azureBar.locator(".iss-react-chip")).toHaveCount(0);
  await expect(page.locator(".toasts")).toContainText("Couldn't add the reaction. Nothing changed. Azure DevOps reactions go on comments only.");
});

test("Description edit, comment, and state close/reopen writes work end-to-end on Forgejo and GitLab pages", async ({ page }) => {
  // Forgejo
  await openIssue(page, "forgejo", FORGEJO_SCOPE, 3, "Forgejo lifecycle target");
  await page.getByRole("button", { name: "Edit description" }).click();
  await page.getByRole("textbox", { name: "Description" }).fill("Updated Forgejo body.");
  const fjBody = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  expect((await fjBody).status()).toBe(200);
  await expect(page.locator(".iss-body").first()).toContainText("Updated Forgejo body.");
  expect(forgejo.issue(3)?.body).toBe("Updated Forgejo body.");

  const fjForm = page.getByRole("form", { name: "Comment" });
  await fjForm.getByRole("textbox", { name: "Comment" }).fill("Forgejo browser comment.");
  const fjComment = page.waitForResponse(isRoute("POST", "/api/issues/item/comment"));
  await fjForm.getByRole("button", { name: "Comment", exact: true }).click();
  expect((await fjComment).status()).toBe(200);
  await expect(page.getByText("Forgejo browser comment.", { exact: true })).toBeVisible();
  expect(forgejo.comments(3).map((c) => c.body)).toEqual(["Forgejo browser comment."]);

  await page.getByRole("button", { name: "State: Open" }).click();
  const fjClose = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Closed", exact: true }).click();
  expect((await fjClose).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Closed" })).toBeVisible();
  expect(forgejo.issue(3)?.state).toBe("closed");

  await page.getByRole("button", { name: "State: Closed" }).click();
  const fjReopen = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Open", exact: true }).click();
  expect((await fjReopen).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Open" })).toBeVisible();
  expect(forgejo.issue(3)?.state).toBe("open");

  // GitLab
  await openIssue(page, "gitlab", GITLAB_SCOPE, 3, "GitLab lifecycle target");
  await page.getByRole("button", { name: "Edit description" }).click();
  await page.getByRole("textbox", { name: "Description" }).fill("Updated GitLab body.");
  const glBody = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  expect((await glBody).status()).toBe(200);
  await expect(page.locator(".iss-body").first()).toContainText("Updated GitLab body.");
  expect(gitlab.issue(3)?.description).toBe("Updated GitLab body.");

  const glForm = page.getByRole("form", { name: "Comment" });
  await glForm.getByRole("textbox", { name: "Comment" }).fill("GitLab browser comment.");
  const glComment = page.waitForResponse(isRoute("POST", "/api/issues/item/comment"));
  await glForm.getByRole("button", { name: "Comment", exact: true }).click();
  expect((await glComment).status()).toBe(200);
  await expect(page.getByText("GitLab browser comment.", { exact: true })).toBeVisible();
  expect((gitlab.issue(3)?.notes ?? []).map((n) => n.body)).toEqual(["GitLab browser comment."]);

  await page.getByRole("button", { name: "State: Open" }).click();
  const glClose = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Closed", exact: true }).click();
  expect((await glClose).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Closed" })).toBeVisible();
  expect(gitlab.issue(3)?.state).toBe("closed");

  await page.getByRole("button", { name: "State: Closed" }).click();
  const glReopen = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Open", exact: true }).click();
  expect((await glReopen).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Open" })).toBeVisible();
  expect(gitlab.issue(3)?.state).toBe("opened");
});

test("Description edit, comment, and state transition writes work end-to-end on Linear and Azure DevOps pages", async ({ page }) => {
  // Linear
  const linearIssue = seedLinear({ title: unique("Linear lifecycle"), state: "In Progress" });
  await openIssue(page, "linear", LINEAR_SCOPE, linearIssue.key, linearIssue.title);
  await page.getByRole("button", { name: "Edit description" }).click();
  await page.getByRole("textbox", { name: "Description" }).fill("Updated Linear body.");
  const linBody = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  expect((await linBody).status()).toBe(200);
  await expect(page.locator(".iss-body").first()).toContainText("Updated Linear body.");
  expect(linearIssue.body).toBe("Updated Linear body.");

  const linForm = page.getByRole("form", { name: "Comment" });
  await linForm.getByRole("textbox", { name: "Comment" }).fill("Linear browser comment.");
  const linComment = page.waitForResponse(isRoute("POST", "/api/issues/item/comment"));
  await linForm.getByRole("button", { name: "Comment", exact: true }).click();
  expect((await linComment).status()).toBe(200);
  await expect(page.getByText("Linear browser comment.", { exact: true })).toBeVisible();
  expect(linearIssue.comments.map((c) => c.body)).toEqual(["Linear browser comment."]);

  await page.getByRole("button", { name: "State: In Progress" }).click();
  const linClose = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Done", exact: true }).click();
  expect((await linClose).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Done" })).toBeVisible();
  expect(linearIssue.state).toBe("Done");

  await page.getByRole("button", { name: "State: Done" }).click();
  const linReopen = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "In Progress", exact: true }).click();
  expect((await linReopen).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: In Progress" })).toBeVisible();
  expect(linearIssue.state).toBe("In Progress");

  // Azure DevOps
  const azureIssue = seedAzure({ title: unique("Azure lifecycle"), state: "Active" });
  await openIssue(page, "azure_devops", AZURE_SCOPE, azureIssue.id, azureIssue.title);
  await page.getByRole("button", { name: "Edit description" }).click();
  await page.getByRole("textbox", { name: "Description" }).fill("Updated Azure body.");
  const azBody = page.waitForResponse(isRoute("POST", "/api/issues/item/update"));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  expect((await azBody).status()).toBe(200);
  await expect(page.locator(".iss-body").first()).toContainText("Updated Azure body.");
  expect(azureIssue.body).toBe("Updated Azure body.");

  const azForm = page.getByRole("form", { name: "Comment" });
  await azForm.getByRole("textbox", { name: "Comment" }).fill("Azure browser comment.");
  const azComment = page.waitForResponse(isRoute("POST", "/api/issues/item/comment"));
  await azForm.getByRole("button", { name: "Comment", exact: true }).click();
  expect((await azComment).status()).toBe(200);
  await expect(page.getByText("Azure browser comment.", { exact: true })).toBeVisible();
  expect(azureIssue.comments.map((c) => c.body)).toEqual(["Azure browser comment."]);

  await page.getByRole("button", { name: "State: Active" }).click();
  const azClose = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Closed", exact: true }).click();
  expect((await azClose).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Closed" })).toBeVisible();
  expect(azureIssue.state).toBe("Closed");

  await page.getByRole("button", { name: "State: Closed" }).click();
  const azReopen = page.waitForResponse(isRoute("POST", "/api/issues/item/state"));
  await page.getByRole("menu", { name: "Change the state" }).getByRole("menuitem", { name: "Active", exact: true }).click();
  expect((await azReopen).status()).toBe(200);
  await expect(page.getByRole("button", { name: "State: Active" })).toBeVisible();
  expect(azureIssue.state).toBe("Active");
});
