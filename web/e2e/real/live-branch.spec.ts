import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { openExplorer, openPanelTab, startProject, type Service } from "./service";

/**
 * A checkout or commit made outside the app, in the project folder, reaches an open window without a reload: the title bar's
 * branch, Code’s branch and the Changes panel all follow it. The branch comes from the service's own `vcs-branch` stream
 * (a real orbynd watching a real Git checkout), not from frames injected in the page. Not asserted: a detached HEAD, a
 * worktree other than the primary checkout, or a service with no shared stream.
 */
let service: Service;
let projectId = "";

const git = (...args: string[]) =>
  execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.com", ...args], { cwd: service.repo, encoding: "utf8" }).trim();

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true }));
});
test.afterAll(async () => { await service?.stop(); });

test("an outside checkout and commit move the title bar, Code and the Changes panel without a reload", async ({ page }) => {
  const before = git("rev-parse", "--abbrev-ref", "HEAD");
  const next = "live-branch-outside";
  const { id } = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "Live branch", worktree: null, skill_profile: null,
  });
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${id}`);
  const branch = page.getByRole("button", { name: "Git", exact: true });
  await expect(branch).toContainText(before, { timeout: 30_000 });
  const panel = await openPanelTab(page, "Diff");
  await expect(panel.locator("[data-diff-file]")).toHaveCount(0);

  await openExplorer(page, service.repo);
  const status = page.locator(".code-status");
  await expect(status).toContainText(before);

  // The window stays on this page from here: nothing below reloads or navigates.
  const url = page.url();
  // A reload of the same URL would restore the panels and still pass every locator below; a marker on the window does not survive one.
  const marker = `live-${Date.now()}`;
  await page.evaluate((value) => { (window as unknown as { __liveBranch: string }).__liveBranch = value; }, marker);
  git("checkout", "-q", "-b", next);
  writeFileSync(join(service.repo, "live.txt"), "one\n");
  git("add", "live.txt");
  git("commit", "-qm", "Outside commit");
  writeFileSync(join(service.repo, "live.txt"), "one\ntwo\n");

  await expect(status).toContainText(next, { timeout: 30_000 });
  await page.getByRole("group", { name: "Workspace mode" }).getByRole("button", { name: "Chat", exact: true }).click();
  await expect(branch).toContainText(next, { timeout: 30_000 });
  await expect(branch).not.toContainText(before);
  await expect(panel.locator("[data-diff-file='live.txt']")).toBeVisible({ timeout: 30_000 });
  expect(page.url()).toBe(url);
  expect(await page.evaluate(() => (window as unknown as { __liveBranch?: string }).__liveBranch)).toBe(marker);
});
