import { expect, test, type Page } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/** Starting threads and the sidebar's way back to them, through the real service. */

interface Listed {
  id: string;
  title: string;
  model: string | null;
  cwd: string;
  worktree: { path: string; branch: string } | null;
  active_run: { state: string } | null;
  lifecycle: { settled_at: string | null };
}

let service: Service;
let projectId = "";
let engine = "";

const box = (page: Page) => page.getByRole("textbox", { name: /^Message/ });
const row = (page: Page, title: string) => page.locator("li[data-thread-item]").filter({ hasText: title });
const threads = () => service.api<Listed[]>("GET", `/api/threads?project_id=${projectId}`);
const openDraft = async (page: Page) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await expect(box(page)).toBeVisible();
};
const newThread = (title: string, worktree: string | null = null) =>
  service.api<Listed>("POST", "/api/threads", { project_id: projectId, engine, model: null, title, worktree, skill_profile: null });

test.beforeAll(async () => {
  let engines;
  ({ service, projectId, engines } = await startProject({ scenes: true }));
  engine = engines.find((entry) => /codex/i.test(entry.name))?.id ?? engines[0]?.id ?? "";
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

test("mod+enter starts in the background, and each send gets its own worktree", async ({ page }) => {
  await openDraft(page);
  await page.getByRole("button", { name: "Current checkout" }).click();
  await page.getByRole("menuitem", { name: "New worktree" }).click();
  await page.getByRole("textbox", { name: "Worktree purpose" }).fill("fix");
  const before = (await threads()).length;
  for (const prompt of ["first background", "second background"]) {
    await box(page).fill(prompt);
    await box(page).press("ControlOrMeta+Enter");
    await expect(box(page)).toHaveValue("");
  }
  await expect(page).toHaveURL(/#\/new\//);
  await expect(page.getByRole("textbox", { name: "Worktree purpose" })).toHaveValue("fix");
  await expect.poll(async () => (await threads()).length).toBe(before + 2);
  const made = (await threads()).filter((thread) => thread.worktree?.path.includes("fix"));
  expect(new Set(made.map((thread) => thread.cwd)).size).toBe(2);
  for (const thread of made) await settled(service, thread.id);
});

test("mod+alt+enter sends and leaves a fresh draft", async ({ page }) => {
  await openDraft(page);
  await send(page, "[scene:usage] one");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  await box(page).fill("[scene:usage] two");
  await box(page).press("ControlOrMeta+Alt+Enter");
  await expect(page).toHaveURL(/#\/new\//);
  await expect.poll(async () => JSON.stringify(await service.api("GET", `/api/threads/${id}/messages?limit=10`))).toContain("two");
  await settled(service, id);
});

test("a thread starts in another's worktree", async ({ page }) => {
  const first = await newThread("Worktree owner", "shared-place");
  await openDraft(page);
  await row(page, "Worktree owner").click({ button: "right" });
  await page.getByRole("menuitem", { name: "New chat in this worktree" }).click();
  await expect(page.getByRole("button", { name: "This worktree" })).toBeVisible();
  await send(page, "[scene:usage] same place");
  await expect(page).toHaveURL(/#\/threads\//);
  const second = await service.api<Listed>("GET", `/api/threads/${threadIdOf(page)}`);
  expect(second.cwd).toBe(first.cwd);
  expect(second.worktree?.branch).toBe(first.worktree?.branch);
  await settled(service, second.id);
});

test("a thread's reference is its chip, then its pull request", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const thread = await newThread("Reference me");
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await box(page).click();
  await box(page).press("ControlOrMeta+Shift+c");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(`[Reference me](orbyn://thread/${thread.id})`);
  await row(page, "Reference me").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Copy" }).click();
  await expect(page.getByRole("menuitem", { name: "Chat ID" })).toBeVisible();
});

test("an unsent draft has a row that opens it, and discarding it can be undone", async ({ page }) => {
  const thread = await newThread("Somewhere else");
  await openDraft(page);
  await box(page).fill("half a thought");
  await page.locator(`li[data-thread-item="${thread.id}"] a`).click();
  await expect(page).toHaveURL(/#\/threads\//);
  const draft = page.locator("li.draft-row");
  await expect(draft).toContainText("half a thought");
  await expect(draft).toContainText("Unsent");
  await draft.hover();
  await draft.getByRole("button", { name: "Discard draft" }).click();
  await expect(draft).toBeHidden();
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect(draft).toContainText("half a thought");
  await draft.locator("a").click();
  await expect(box(page)).toHaveValue("half a thought");
  await box(page).fill("");
});

test("files dropped on a row wait in that thread's composer", async ({ page }) => {
  const thread = await newThread("Drop here");
  await openDraft(page);
  const files = await page.evaluateHandle(() => {
    const data = new DataTransfer();
    data.items.add(new File(["hello"], "dropped.txt", { type: "text/plain" }));
    return data;
  });
  await row(page, "Drop here").dispatchEvent("dragover", { dataTransfer: files });
  await row(page, "Drop here").dispatchEvent("drop", { dataTransfer: files });
  await expect(page).toHaveURL(new RegExp(thread.id));
  await expect(page.getByRole("list", { name: "Attachments" })).toContainText("dropped.txt");
  await expect(page.getByRole("button", { name: "Remove dropped.txt" })).toBeVisible();
});

test("the open thread follows its lifecycle without leaving its route", async ({ page }) => {
  const selected = await newThread("Selected lifecycle");
  const route = `#/threads/${selected.id}`;
  const item = page.locator(`li[data-thread-item="${selected.id}"]`);
  const current = () => service.api<Listed>("GET", `/api/threads/${selected.id}`);
  await page.goto(`${service.page}${route}`);
  await expect(item).toHaveAttribute("data-section", "active");
  await service.api("POST", `/api/threads/${selected.id}/runs`, { prompt: "[hang]" });
  await expect.poll(async () => (await current()).active_run?.state).toBe("running");
  await expect(item.getByRole("link", { name: /Selected lifecycle.*Working/ })).toBeVisible();
  await expect(item).toHaveCount(1);
  await expect(page).toHaveURL((url) => url.hash === route);
  await service.api("POST", `/api/threads/${selected.id}/force-stop`, {});
  await expect.poll(async () => (await current()).active_run).toBeNull();
  await expect(item.getByRole("link", { name: /Working/ })).toHaveCount(0);
  await expect(item).toHaveAttribute("data-section", "active");
  await expect(page).toHaveURL((url) => url.hash === route);
  await service.api("PATCH", `/api/threads/${selected.id}`, { settled: true });
  await expect.poll(async () => (await current()).lifecycle.settled_at).toEqual(expect.any(String));
  await expect(item).toHaveAttribute("data-section", "settled");
  await expect(page).toHaveURL((url) => url.hash === route);
});

test("the project folder menu and pen button start a thread", async ({ page }) => {
  // Before the app starts, since it writes its own preferences back while it loads.
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ projectFolders: true })));
  await page.goto(service.page);
  const folder = page.locator(".folder-head").first();
  await folder.locator(".folder-toggle").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Copy path" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Project settings" })).toBeVisible();
  await page.getByRole("menuitem", { name: "New chat", exact: true }).click();
  await expect(page).toHaveURL((url) => url.hash === `#/new/${projectId}`);
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("link", { name: "New chat", exact: true }).click();
  await expect(page).toHaveURL((url) => url.hash === "#/new" || url.hash === `#/new/${projectId}`);
  const existing = await newThread("Return to the project");
  await page.goto(`${service.page}#/threads/${existing.id}`);
  await expect(page.getByRole("heading", { name: existing.title })).toBeVisible();
  await folder.hover();
  await folder.getByRole("link", { name: /^New chat in / }).click();
  await expect(page).toHaveURL((url) => url.hash === `#/new/${projectId}`);
});
