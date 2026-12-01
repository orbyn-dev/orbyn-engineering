import { expect, test, type Page } from "@playwright/test";
import { basename } from "node:path";
import { projectSettingsUrl, startProject, type Service } from "./service";

/**
 * The Path classes read-only banner against the real service (classes-readonly). The service labels a project's checkout by its
 * folder name, and the page compares that with the folder of the checkout the last open thread runs in:
 * - a thread in a worktree of the project, with the project read at the primary checkout: the banner, "in the checkout <folder>";
 * - a thread in the primary checkout: no banner;
 * - a project registered at that worktree: the real read says `linked_worktree`, labels it by the worktree's folder (never its
 *   branch), and a thread working there gets no banner.
 * Not covered: the Start a thread here button for a linked worktree is a component test (it needs a thread of ours that works
 * in a worktree of a project registered at it, which this launch never makes).
 */

interface Listed { id: string; cwd: string; worktree: { path: string; branch: string } | null }
interface ClassesRead { worktree?: string | null; linked_worktree?: boolean }

let service: Service;
let projectId = "";
let engine = "";

test.beforeAll(async () => {
  const started = await startProject({ crewPreview: true });
  service = started.service;
  projectId = started.projectId;
  engine = started.engines[0]?.id ?? "";
  expect(engine, "the service lists an engine").not.toBe("");
});
test.afterAll(() => service?.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1280, height: 792 }));

const thread = (project: string, worktree: string | null, title: string) =>
  service.api<Listed>("POST", "/api/threads", { project_id: project, engine, model: null, title, worktree, skill_profile: null });

/** Opens the thread so it is the last one open, then the Crew settings page, without a reload. */
async function openClassesAfter(page: Page, threadId: string, url: string) {
  await page.goto(`${service.page}#/threads/${encodeURIComponent(threadId)}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  const read = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/crew/classes" && response.request().method() === "GET");
  await page.evaluate((target) => { window.location.hash = new URL(target).hash; }, url);
  return (await read).json() as Promise<ClassesRead>;
}

test("a thread in a worktree of the project gets the banner, naming the project's checkout by its folder", async ({ page }) => {
  const inWorktree = await thread(projectId, "banner-wt", "In a worktree");
  expect(inWorktree.worktree).not.toBeNull();
  const read = await openClassesAfter(page, inWorktree.id, await projectSettingsUrl(service, projectId, "crew"));
  expect(read.worktree).toBe(basename(service.repo));
  expect(read.linked_worktree).toBe(false);
  const banner = page.getByRole("note", { name: "Read-only" });
  await expect(banner).toContainText(`.orbyn/crew.json is in the checkout ${basename(service.repo)}. Classes here can be read, not changed.`);
  await expect(banner.getByRole("button", { name: "Start a thread here" })).toBeVisible();
});

test("a thread in the project's own checkout gets no banner", async ({ page }) => {
  const own = await thread(projectId, null, "In the checkout");
  expect(own.worktree).toBeNull();
  await openClassesAfter(page, own.id, await projectSettingsUrl(service, projectId, "crew"));
  await expect(page.getByRole("table", { name: "Path classes" })).toBeVisible();
  await expect(page.getByRole("note", { name: "Read-only" })).toHaveCount(0);
});

test("a project registered at a linked worktree is read under its folder name, and its own thread gets no banner", async ({ page }) => {
  const made = await thread(projectId, "linked-wt", "Makes the worktree");
  const path = made.worktree?.path ?? "";
  expect(path).not.toBe("");
  const linked = await service.api<{ id: string }>("POST", "/api/projects/add", { path });
  await service.api("POST", `/api/projects/${linked.id}/trust`);
  const inside = await thread(linked.id, null, "Inside the linked checkout");
  const read = await openClassesAfter(page, inside.id, await projectSettingsUrl(service, linked.id, "crew"));
  // The label is the worktree's folder, never its branch (a branch may carry a slash).
  expect(read.worktree).toBe(basename(path));
  expect(read.worktree).not.toBe(made.worktree?.branch);
  expect(read.linked_worktree).toBe(true);
  await expect(page.getByRole("table", { name: "Path classes" })).toBeVisible();
  await expect(page.getByRole("note", { name: "Read-only" })).toHaveCount(0);
});
