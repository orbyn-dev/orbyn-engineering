import { expect, test, type Page, type Request } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { openExplorer, startProject, type Service } from "./service";

/**
 * F70 / #2776 (frame repo-choice-explorer): the repository chip in the left bar's Files header, through a real `orbynd`
 * with `ORBYN_MULTI_REPO=1` and the real page.
 *
 * A thread in two repositories draws one chip over the explorer's tree, naming the primary repository until another is
 * picked. It is the same choice as the thread header's chip: picking in either changes both, and the tree is read with
 * the picked repository's `repo_id` (none for the primary). A thread in one repository draws no chip and reads no
 * `repo_id`. Each repository holds one file the other lacks, so a tree read for the wrong repository cannot pass.
 */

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
  const secondRepoId = (await trustRepository(secondRepo)).id;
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

const sidebarChip = (page: Page) => page.getByRole("navigation", { name: "Workspace" }).getByRole("button", { name: /^Repository:/ });
const headerChip = (page: Page) => page.locator("header.topbar").getByRole("button", { name: /^Repository:/ });
const row = (page: Page, file: string) => page.getByRole("tree", { name: "Projects, worktrees and files" }).getByRole("treeitem", { name: new RegExp(`^${file.replace(".", "\\.")}`) });

/** Records each file-tree read of the thread, so what the page sent can be checked. */
function recordTreeReads(page: Page): URL[] {
  const reads: URL[] = [];
  page.on("request", (request: Request) => {
    const url = new URL(request.url());
    if (request.method() === "GET" && url.pathname === `/api/threads/${threadId}/files`) reads.push(url);
  });
  return reads;
}

test("a thread in two repositories draws one chip, the primary by default, shared with the header chip", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const reads = recordTreeReads(page);
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await openExplorer(page);

  // The primary until another is picked, named in both places; its tree is read with no repo_id.
  await expect(sidebarChip(page)).toHaveAccessibleName(`Repository: ${primaryName}`);
  await expect(headerChip(page)).toHaveAccessibleName(`Repository: ${primaryName}`);
  await expect(row(page, "primary-only.txt")).toBeVisible();
  await expect(row(page, "second-only.txt")).toHaveCount(0);
  expect(reads.length).toBeGreaterThan(0);
  expect(reads.every((url) => !url.searchParams.has("repo_id"))).toBe(true);

  // The menu lists the thread's repositories, the picked one checked.
  await sidebarChip(page).click();
  const menu = page.getByRole("menu", { name: "Repository" });
  await expect(menu.getByRole("menuitem")).toHaveCount(2);
  await expect(menu.getByRole("menuitem", { name: primaryName, exact: true })).toBeVisible();

  // Picking the second repository in the explorer changes the header's chip too, and its tree is read with its id.
  reads.length = 0;
  await menu.getByRole("menuitem", { name: secondName, exact: true }).click();
  await expect(sidebarChip(page)).toHaveAccessibleName(`Repository: ${secondName}`);
  await expect(headerChip(page)).toHaveAccessibleName(`Repository: ${secondName}`);
  await expect(row(page, "second-only.txt")).toBeVisible();
  await expect(row(page, "primary-only.txt")).toHaveCount(0);
  expect(reads.some((url) => url.searchParams.get("repo_id") !== null && url.searchParams.get("path") === "")).toBe(true);

  // Picking the primary in the header puts the explorer's chip and tree back, with no repo_id again.
  reads.length = 0;
  await headerChip(page).click();
  await page.getByRole("menu", { name: "Repository" }).getByRole("menuitem", { name: primaryName, exact: true }).click();
  await expect(sidebarChip(page)).toHaveAccessibleName(`Repository: ${primaryName}`);
  await expect(row(page, "primary-only.txt")).toBeVisible();
  await expect(row(page, "second-only.txt")).toHaveCount(0);
  // The primary's tree may be kept from before, so a read is not required; one that is made leaves repo_id out.
  expect(reads.every((url) => !url.searchParams.has("repo_id"))).toBe(true);
});

test("a thread in one repository draws no chip and reads its tree without a repo_id", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const ordinary = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Ordinary thread" });
  const reads: URL[] = [];
  page.on("request", (request: Request) => {
    const url = new URL(request.url());
    if (request.method() === "GET" && url.pathname.startsWith(`/api/threads/${ordinary.id}/files`)) reads.push(url);
  });
  await page.goto(`${service.page}#/threads/${ordinary.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await openExplorer(page);
  await expect(page.getByRole("button", { name: /^Repository:/ })).toHaveCount(0);
  expect(reads.every((url) => !url.searchParams.has("repo_id"))).toBe(true);
});
