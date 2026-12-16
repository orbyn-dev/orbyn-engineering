import { expect, test, type Page } from "@playwright/test";
import { basename } from "node:path";
import type { CrewClassesView } from "../../src/generated/CrewClassesView";
import type { ProjectCrewProfile } from "../../src/generated/ProjectCrewProfile";
import { startProject, type Service } from "./service";

/** The service still exposes checkout-specific classes. Settings now reads Crew profiles. */
interface Listed { id: string; cwd: string; worktree: { path: string; branch: string } | null }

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

async function checkoutReads(page: Page, project: string, opened: Listed) {
  const [byProject, byThread] = await Promise.all([
    service.api<CrewClassesView>("GET", `/api/crew/classes?project=${encodeURIComponent(project)}`),
    service.api<CrewClassesView>("GET", `/api/crew/classes?thread=${encodeURIComponent(opened.id)}`),
  ]);
  expect(byProject.thread ?? null).toBeNull();
  expect(byThread.thread).toBe(opened.id);
  expect(byThread.worktree).toBe(opened.worktree?.branch ?? basename(opened.cwd));
  expect(byThread.commit).toBeTruthy();
  expect(byProject.commit).toBe(byThread.commit);

  await page.goto(`${service.page}#/threads/${encodeURIComponent(opened.id)}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  const profile = page.waitForResponse((response) =>
    response.request().method() === "GET" && new URL(response.url()).pathname === `/api/crew/projects/${project}/profile`);
  await page.evaluate(() => { window.location.hash = "#/settings/crew"; });
  const response = await profile;
  expect(response.status()).toBe(200);
  expect((await response.json() as ProjectCrewProfile).project_id).toBe(project);
  const settings = page.getByRole("region", { name: "Settings", exact: true });
  await expect(settings.getByRole("tablist", { name: "Default mode for new threads" })).toBeVisible();
  await expect(settings.getByRole("table", { name: "Path classes" })).toHaveCount(0);
  await expect(settings.getByRole("note", { name: "Read-only" })).toHaveCount(0);
  return { byProject, byThread };
}

test("project classes use the primary folder while a worktree thread reads its branch", async ({ page }) => {
  const opened = await thread(projectId, "banner-wt", "In a worktree");
  expect(opened.worktree).not.toBeNull();
  const { byProject, byThread } = await checkoutReads(page, projectId, opened);
  expect(byProject.worktree).toBe(basename(service.repo));
  expect(byProject.linked_worktree).toBe(false);
  expect(byThread.linked_worktree).toBe(true);
  expect(byThread.worktree).not.toBe(byProject.worktree);
});

test("primary checkout and its thread read the same folder", async ({ page }) => {
  const own = await thread(projectId, null, "In the checkout");
  expect(own.worktree).toBeNull();
  const { byProject, byThread } = await checkoutReads(page, projectId, own);
  expect(byProject.worktree).toBe(basename(service.repo));
  expect(byThread.worktree).toBe(byProject.worktree);
  expect(byProject.linked_worktree).toBe(false);
  expect(byThread.linked_worktree).toBe(false);
});

test("a registered linked checkout and its own thread both use the folder name", async ({ page }) => {
  const made = await thread(projectId, "linked-wt", "Makes the worktree");
  const path = made.worktree?.path ?? "";
  expect(path).not.toBe("");
  const linked = await service.api<{ id: string }>("POST", "/api/projects/add", { path });
  await service.api("POST", `/api/projects/${linked.id}/trust`);
  const inside = await thread(linked.id, null, "Inside the linked checkout");
  const { byProject, byThread } = await checkoutReads(page, linked.id, inside);
  expect(byProject.worktree).toBe(basename(path));
  expect(byProject.worktree).not.toBe(made.worktree?.branch);
  expect(byThread.worktree).toBe(byProject.worktree);
  expect(byProject.linked_worktree).toBe(true);
  expect(byThread.linked_worktree).toBe(true);
});
