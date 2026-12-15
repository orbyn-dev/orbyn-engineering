import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/** Changes and the thread header share one repository choice. Open files through Changes
 * to check that the editor reads the correct checkout after the sidebar explorer was removed. */

test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 900 };

interface RepoRow {
  id: string;
  name: string;
  path: string;
  trusted: boolean;
}
interface TaskFolder {
  root: string;
  repos: { repo_id: string; name: string }[];
}

let service: Service;
let projectId = "";
let threadId = "";
let primaryName = "";
let secondName = "";
let secondRepoId = "";

const git = (folder: string, ...args: string[]) => execFileSync("git", args, { cwd: folder, stdio: "ignore" });

/** A real Git repository with one commit on main. */
function makeRepo(parent: string, name: string): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First"]]) git(path, ...args);
  return path;
}

/** Registers and trusts one repository of the project through the real routes. */
async function trustRepository(path: string): Promise<RepoRow> {
  const view = await service.api<{ repositories: RepoRow[] }>("GET", `/api/projects/${projectId}/repos`);
  const found = view.repositories.find((entry) => entry.path === path);
  const repository = found ?? (await service.api<RepoRow>("POST", `/api/projects/${projectId}/repos/add-folder`, { path }));
  if (!repository.trusted) await service.api("POST", `/api/projects/${projectId}/repos/${repository.id}/trust`);
  return repository;
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ multiRepo: true, fakeEngines: true }));
  const secondRepo = makeRepo(dirname(service.dataDir), "second-repo");
  secondRepoId = (await trustRepository(secondRepo)).id;
  const thread = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repo-threads`, {
    repos: [{ repo_id: projectId, base_branch: "main" }, { repo_id: secondRepoId, base_branch: "main" }],
    engine: "codex",
    model: null,
    permission_mode: "supervised",
  });
  threadId = thread.id;
  const folder = await service.api<TaskFolder>("GET", `/api/threads/${threadId}/task-folder`);
  const primary = folder.repos.find((repo) => repo.repo_id === projectId);
  const second = folder.repos.find((repo) => repo.repo_id === secondRepoId);
  if (!primary || !second) throw new Error("The task folder is missing a repository.");
  primaryName = primary.name;
  secondName = second.name;
  writeFileSync(join(folder.root, primaryName, "primary-only.txt"), "primary\n");
  writeFileSync(join(folder.root, secondName, "second-only.txt"), "second\n");
});
test.afterAll(() => service.stop());

const headerChip = (page: Page) => page.locator("header.topbar").getByRole("button", { name: /^Repository:/ });

async function openChangedFile(page: Page, id: string, file: string, text: string, repoId: string | null) {
  const panel = await openPanelTab(page, "Changes");
  await panel.locator(`[data-diff-row="${file}"]`).click();
  await panel.getByRole("button", { name: `Actions for ${file}`, exact: true }).click();
  const read = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return response.request().method() === "GET" && url.pathname === `/api/threads/${id}/files/content` && url.searchParams.get("path") === file;
  });
  await page.getByRole("menuitem", { name: "Open in tab", exact: true }).click();
  const response = await read;
  expect(response.status()).toBe(200);
  expect(new URL(response.url()).searchParams.get("repo_id")).toBe(repoId);
  await expect(panel.getByRole("textbox", { name: `Edit ${file}` })).toHaveValue(text);
}

test("Changes shares the repository choice with the header and opens files in their own checkout", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(headerChip(page)).toHaveAccessibleName(`Repository: ${primaryName}`);
  const panel = await openPanelTab(page, "Changes");
  const primary = panel.getByRole("group", { name: `${primaryName} changes`, exact: true });
  const second = panel.getByRole("group", { name: `${secondName} changes`, exact: true });
  await expect(primary.getByText("primary-only.txt", { exact: true })).toBeVisible();
  await expect(primary.getByText("second-only.txt", { exact: true })).toHaveCount(0);
  await expect(second.getByText("second-only.txt", { exact: true })).toBeVisible();
  await expect(second.getByText("primary-only.txt", { exact: true })).toHaveCount(0);
  await panel.getByRole("button", { name: "Scope: Working tree" }).click();
  await page.getByRole("menu", { name: "Scope" }).getByRole("menuitem", { name: "Commit", exact: true }).click();
  await expect(page.getByRole("menu", { name: "Commit" })).toBeVisible();
  await page.keyboard.press("Escape");

  const chip = panel.getByRole("button", { name: /^Repository:/ });
  await expect(chip).toHaveAccessibleName(`Repository: ${primaryName}`);
  await chip.click();
  const menu = page.getByRole("menu", { name: "Repository" });
  await expect(menu.getByRole("menuitem")).toHaveCount(2);
  await expect(menu.getByRole("menuitem", { name: primaryName, exact: true })).toBeVisible();
  await menu.getByRole("menuitem", { name: secondName, exact: true }).click();
  await expect(chip).toHaveAccessibleName(`Repository: ${secondName}`);
  await expect(headerChip(page)).toHaveAccessibleName(`Repository: ${secondName}`);
  await headerChip(page).click();
  await menu.getByRole("menuitem", { name: primaryName, exact: true }).click();
  await expect(chip).toHaveAccessibleName(`Repository: ${primaryName}`);

  await panel.getByRole("button", { name: "Scope: Commit" }).click();
  await page.getByRole("menu", { name: "Scope" }).getByRole("menuitem", { name: "Working tree", exact: true }).click();
  await openChangedFile(page, threadId, "primary-only.txt", "primary\n", null);
  await openChangedFile(page, threadId, "second-only.txt", "second\n", secondRepoId);
});

test("a single repository has no chooser and opens files without a repo_id", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const ordinary = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Ordinary thread" });
  writeFileSync(join(service.repo, "ordinary.txt"), "ordinary\n");
  await page.goto(`${service.page}#/threads/${ordinary.id}`);
  await openChangedFile(page, ordinary.id, "ordinary.txt", "ordinary\n", null);
  await expect(page.getByRole("button", { name: /^Repository:/ })).toHaveCount(0);
});
