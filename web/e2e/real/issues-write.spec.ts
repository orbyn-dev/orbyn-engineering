import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * R15 and F68, the issue writes that had no real-service run: a create from the New issue dialog, a create that starts from a
 * repository template file, and a reaction on an issue, through a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh`. No
 * real GitHub is contacted: the stand-in answers the REST create, the contents API for `.github/ISSUE_TEMPLATE`, the issue's
 * node id and the add/remove reaction mutations the service makes, and holds what it was given.
 *
 * Not covered, and why: the four other trackers need a keychain token to connect (an owner action); Forgejo's template files
 * are not read yet (#1548); a refused create and the unknown-outcome path need a failing forge; comment reactions (the page's
 * bar reacts to the issue itself).
 */

test.setTimeout(60_000);

let service: Service;

const WINDOW = { width: 1500, height: 1000 };

test.beforeAll(async () => {
  // builtUi: false: create and react are writes that need the dev-preview person key, which a production build lacks without a desktop shell
  ({ service } = await startProject({ forge: true, issues: true, fakeEngines: true, builtUi: false }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

/** The REST creates the stand-in `gh` was asked for, oldest first. */
const creates = () => service.ghCalls().filter((call) => call.join(" ").includes("-X POST repos/o/r/issues --input -") && !call.join(" ").includes("/comments"));

async function openDialog(page: Page) {
  await page.goto(`${service.page}#/issues`);
  await page.getByRole("button", { name: "New issue", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New issue" });
  await expect(dialog).toBeVisible();
  return dialog;
}

test("New issue creates one issue through the real route and opens it", async ({ page }) => {
  const dialog = await openDialog(page);
  await dialog.getByRole("textbox", { name: "Title" }).fill("The queue loses a job on restart");
  await dialog.getByRole("textbox", { name: "Description" }).fill("Steps: restart the worker while a job is running.");
  let posts = 0;
  page.on("request", (request) => { if (request.method() === "POST" && new URL(request.url()).pathname === "/api/issues/item/create") posts += 1; });
  const written = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/issues/item/create");
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(posts).toBe(1);
  expect(answer.request().postDataJSON()).toMatchObject({ tracker: "github", scope: "o/r", title: "The queue loses a job on restart", body: "Steps: restart the worker while a job is running." });
  const made = (await answer.json()) as { key: string; title: string };
  expect(made.title).toBe("The queue loses a job on restart");

  // The dialog closes and the new issue's own page opens.
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("heading", { name: "The queue loses a job on restart", exact: true })).toBeVisible();
  // The tracker (the stand-in) was asked for exactly one create, and the service reads the issue back.
  expect(creates()).toHaveLength(1);
  const detail = await service.api<{ title: string; body: string }>("GET", `/api/issues/item?tracker=github&scope=o%2Fr&key=${made.key}`);
  expect(detail.title).toBe("The queue loses a job on restart");
  expect(detail.body).toBe("Steps: restart the worker while a job is running.\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)");
});

test("a template from the repository's files fills the description, and the create names it", async ({ page }) => {
  service.ghEdit(0, { templates: [{ name: "bug_report.md", content: "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug'\n---\n\n**What happened?**\n" }] });
  // Make the optional fields arrive while the Template menu is open.
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  const candidates = (url: URL) => url.pathname === "/api/issues/candidates" && url.searchParams.has("scope");
  await page.route(candidates, async (route) => {
    await held;
    await route.continue();
  });
  const before = creates().length;
  const dialog = await openDialog(page);
  await dialog.getByRole("button", { name: "Template: Blank" }).click();
  const menu = page.getByRole("menu", { name: "Template" });
  // The one line the file's own front matter gives sits under the template's name.
  await expect(menu.getByText("Something is broken")).toBeVisible();
  const loaded = page.waitForResponse((response) => candidates(new URL(response.url())));
  release();
  const response = await loaded;
  expect(response.status()).toBe(200);
  await response.finished();
  // Allow the dialog layout and its resize observer to run before choosing.
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await menu.getByRole("menuitem", { name: "Bug report" }).click({ timeout: 5_000 });
  await expect(dialog.getByRole("group", { name: "Labels" })).toBeVisible();
  await expect(dialog.getByRole("group", { name: "Assignees" })).toBeVisible();
  const description = dialog.getByRole("textbox", { name: "Description" });
  await expect(description).toHaveValue(/What happened\?/);
  await dialog.getByRole("textbox", { name: "Title" }).fill("Crash when the template is used");
  const written = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/issues/item/create");
  await dialog.getByRole("button", { name: "Create issue" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toMatchObject({ tracker: "github", scope: "o/r", title: "Crash when the template is used", template: "bug_report.md" });
  // The template's own labels are never merged into the create.
  expect(answer.request().postDataJSON().labels ?? []).toEqual([]);
  await expect(page.getByRole("heading", { name: "Crash when the template is used", exact: true })).toBeVisible();
  expect(creates()).toHaveLength(before + 1);
  const made = (await answer.json()) as { key: string };
  const detail = await service.api<{ body: string }>("GET", `/api/issues/item?tracker=github&scope=o%2Fr&key=${made.key}`);
  expect(detail.body).toContain("What happened?");
});

test("a repository with no template folder offers no Template row", async ({ page }) => {
  service.ghEdit(0, { templates: undefined });
  const dialog = await openDialog(page);
  await expect(dialog.getByRole("textbox", { name: "Title" })).toBeVisible();
  await expect(dialog.getByRole("button", { name: /^Template:/ })).toHaveCount(0);
});

test("a reaction on an issue is one write, and the bar then shows its count", async ({ page }) => {
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  const bar = page.getByRole("group", { name: "Reactions" });
  let posts = 0;
  page.on("request", (request) => { if (request.method() === "POST" && new URL(request.url()).pathname === "/api/issues/item/react") posts += 1; });
  await bar.getByRole("button", { name: "Add reaction" }).click();
  const written = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/issues/item/react");
  await page.getByRole("menu", { name: "Add reaction" }).getByRole("menuitem", { name: "Heart" }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(posts).toBe(1);
  expect(answer.request().postDataJSON()).toMatchObject({ tracker: "github", scope: "o/r", key: "7", reaction: "heart" });
  await expect(bar.locator(".iss-react-chip")).toHaveText("Heart1");
  // The tracker (the stand-in) was asked to add the reaction: the node id read, then one addReaction mutation.
  const graphql = service.ghCalls().filter((call) => call.some((arg) => arg.includes("OrbynAddReaction")));
  expect(graphql).toHaveLength(1);
});
