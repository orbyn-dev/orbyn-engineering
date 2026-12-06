import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { libraryReady, startService, type Service } from "./service";

/** A fresh install against the real service, which the mock can't reach. */
/** The desktop window less its native title bar. */
const WINDOW = { width: 1280, height: 792 };

let service: Service;

test.beforeAll(async () => {
  // builtUi: false: needs the dev-preview person key, which a production build lacks without a desktop shell (Trust and write actions stay hidden)
  service = await startService({ builtUi: false });
});

test.afterAll(() => service.stop());

test("a fresh install opens the welcome steps and leaves them for the Welcome page", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await page.goto(service.page);
  // The welcome steps open first and are never a gate: one click leaves them for the Welcome page.
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering" })).toBeVisible();
  await page.getByRole("button", { name: "Skip for now" }).click();
  // The shipped empty home is the Welcome page, not a separate first-project screen.
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering", level: 1 })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Add your first project" })).toHaveCount(0);
  const projects = page.getByRole("region", { name: "Projects" });
  await expect(projects).toBeVisible();
  await expect(page.getByRole("region", { name: "Agents" })).toBeVisible();
  await expect(projects.getByRole("button", { name: "Add a folder" })).toBeVisible();
  await expect(projects.getByRole("button", { name: "Clone a repository" })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Workspace" })).toBeVisible();
  await expect(page.getByText(/set up/i)).toHaveCount(0);
  await expect(page.getByText("Skills library")).toBeHidden();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("a folder is added where it is, and a thread can start without a project", async ({ page }) => {
  await libraryReady(service);
  await page.setViewportSize(WINDOW);
  await page.goto(service.page);
  await page.getByRole("button", { name: "Skip for now" }).click();
  // The empty home no longer offers a project-less start; its draft is still the scratch route.
  await page.evaluate(() => (location.hash = "#/new/scratch"));
  await expect(page.getByRole("heading", { name: "What should we work on?" })).toBeVisible();
  await expect(page.getByRole("button", { name: "No project" })).toBeVisible();
  await page.getByRole("textbox", { name: "Message" }).fill("Keep this draft");

  await page.getByRole("button", { name: "No project" }).click();
  await page.getByRole("option", { name: "Add project" }).click();
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByLabel("Folder path").fill(service.folder);
  await palette.getByLabel("Folder path").press("Enter");
  await page.getByRole("button", { name: "Trust folder" }).click();
  await expect(page.locator(".hero-project")).toHaveText("my-folder");
  await expect(page.getByRole("textbox", { name: "Message" })).toHaveValue("Keep this draft");
  expect(existsSync(join(service.folder, ".git"))).toBe(false);

  await page.getByRole("button", { name: "or start without a project" }).click();
  await expect(page.getByRole("button", { name: "No project" })).toBeVisible();
  const thread = await service.api<{ id: string; scratch: boolean }>("POST", "/api/threads", {
    engine: (await service.api<{ id: string }[]>("GET", "/api/engines"))[0]?.id,
    title: "Scratch work",
    model: null,
    worktree: null,
    skill_profile: null,
  });
  expect(thread.scratch).toBe(true);
  await page.reload();
  const row = page.locator("li[data-thread-item]").filter({ hasText: "Scratch work" });
  await expect(row).toContainText("No project");
  await row.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Turn into project" }).click();
  await expect
    .poll(async () => (await service.api<{ scratch: boolean }>("GET", `/api/threads/${thread.id}`)).scratch)
    .toBe(false);
});

test("the pull requests page reads the real list", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await expect(page.getByRole("heading", { name: "Pull requests", exact: true })).toBeVisible();
  // Which end state is the real one depends on the machine: with no forge CLI signed in (a CI runner has gh, signed out) the page
  // asks for the sign-in; otherwise it reads the list and finds it empty. The left bar's count reads the forges first, so the page
  // knows at once and never shows the empty list in between.
  await expect(page.getByRole("heading", { name: /^(No pull requests|Sign in to GitHub)/ })).toBeVisible({ timeout: 15_000 });
});
