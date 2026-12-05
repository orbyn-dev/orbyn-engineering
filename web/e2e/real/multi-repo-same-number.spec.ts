import { expect, test, type Locator, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { startProject, type PullFixture, type Service } from "./service";

/**
 * F70: two repositories of ONE project each have a pull request numbered #7, against a real `orbynd` with
 * `ORBYN_MULTI_REPO=1` and the stand-in `gh` (a fixture that names `repoDir` is answered only in that checkout).
 * The two pull requests differ in title, so a row told apart by its repository name can also be told apart by
 * what it says. No route, response or page state is mocked.
 *
 * Covered: the header list draws both as separate rows (repository name, number, own title); Watch and Unlink
 * on one repository's row send its own `repo_id` and leave the other repository's watch and link alone; and
 * what opening each row does (see the last test: the detail page is addressed by project and number only).
 */

test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 900 };
const SAME = 7;
const PRIMARY_TITLE = "Primary's seven";
const SECOND_TITLE = "Second's seven";

const fixtures: PullFixture[] = [
  { number: SAME, title: PRIMARY_TITLE, headRefName: "seven-primary", baseRefName: "main", author: { login: "ada" }, unlisted: true },
  { number: SAME, title: SECOND_TITLE, headRefName: "seven-second", baseRefName: "main", author: { login: "grace" }, repoDir: "second-repo", unlisted: true },
];

interface RepoRow {
  id: string;
  name: string;
  path: string;
  trusted: boolean;
}
interface TaskFolder {
  root: string;
  branch: string;
  repos: { repo_id: string; name: string; branch: string }[];
}
interface PullLink {
  number: number;
}
interface PullWatchRow {
  repo_id: string;
  number: number;
}

let service: Service;
let projectId = "";
let secondRepoId = "";

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

/** A real Git repository on main with its own bare origin, beside the fixture project. */
function makeRepo(parent: string, name: string, remote: string): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  git(path, "init", "-q", "-b", "main");
  git(path, "add", ".");
  git(path, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First");
  git(path, "remote", "add", "origin", remote);
  git(path, "push", "-q", "origin", "main");
  return path;
}

/** Registers and trusts one repository of the project through the real routes. */
async function trustRepository(path: string): Promise<RepoRow> {
  const view = await service.api<{ repositories: RepoRow[] }>("GET", `/api/projects/${projectId}/repos`);
  const found = view.repositories.find((row) => row.path === path);
  const repository = found ?? (await service.api<RepoRow>("POST", `/api/projects/${projectId}/repos/add-folder`, { path }));
  if (!repository.trusted) await service.api("POST", `/api/projects/${projectId}/repos/${encodeURIComponent(repository.id)}/trust`);
  return repository;
}

const repoQuery = (repoId?: string) => (repoId ? `?repo_id=${encodeURIComponent(repoId)}` : "");

const link = (threadId: string, repoId: string | undefined, number: number) =>
  service.api<void>("POST", `/api/threads/${threadId}/pulls${repoQuery(repoId)}`, { number });

async function links(threadId: string, repoId?: string): Promise<number[]> {
  const rows = await service.api<PullLink[]>("GET", `/api/threads/${threadId}/pulls${repoQuery(repoId)}`);
  return rows.map((row) => row.number);
}

async function watchesOf(threadId: string, repoId?: string): Promise<PullWatchRow[]> {
  return service.api<PullWatchRow[]>("GET", `/api/threads/${threadId}/watches${repoQuery(repoId)}`);
}

async function openThread(page: Page, threadId: string): Promise<Locator> {
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/threads/${threadId}`);
  const chip = page.locator(".pr-chip");
  await expect(chip).toBeVisible({ timeout: 30_000 });
  return chip;
}

async function openChip(page: Page, chip: Locator): Promise<Locator> {
  await chip.click();
  const dialog = page.getByRole("dialog", { name: "Pull requests" });
  await expect(dialog).toBeVisible();
  return dialog;
}


/** The one `.pr-row` holding the row button with this exact accessible label (the button's parent). */
const rowFor = (dialog: Locator, label: string) => dialog.getByRole("button", { name: label, exact: true }).locator("..");

async function startThread(): Promise<{ id: string; primary: string; second: string }> {
  const thread = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repo-threads`, {
    repos: [
      { repo_id: projectId, base_branch: "main" },
      { repo_id: secondRepoId, base_branch: "main" },
    ],
    engine: "codex",
    model: null,
    permission_mode: "supervised",
  });
  const folder = await service.api<TaskFolder>("GET", `/api/threads/${thread.id}/task-folder`);
  const primary = folder.repos.find((repo) => repo.repo_id === projectId)?.name;
  const second = folder.repos.find((repo) => repo.repo_id === secondRepoId)?.name;
  if (!primary || !second) throw new Error("The task folder is missing a repository.");
  await link(thread.id, undefined, SAME);
  await link(thread.id, secondRepoId, SAME);
  return { id: thread.id, primary, second };
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ multiRepo: true, fakeEngines: true, forge: fixtures }));
  const run = dirname(service.dataDir);
  const secondRemote = join(run, "github.com/o/second.git");
  mkdirSync(dirname(secondRemote), { recursive: true });
  git(run, "init", "-q", "--bare", "-b", "main", secondRemote);
  secondRepoId = (await trustRepository(makeRepo(run, "second-repo", secondRemote))).id;
});
test.afterAll(() => service.stop());

test("the list shows the two #7 as two rows, each named by its repository and titled by its own pull request", async ({ page }) => {
  const thread = await startThread();
  const chip = await openThread(page, thread.id);
  await expect(chip).toHaveText("PRs 2", { timeout: 30_000 });
  const dialog = await openChip(page, chip);
  await expect(dialog.locator(".pr-open")).toHaveCount(2);
  await expect(dialog.getByRole("button", { name: `${thread.primary} #${SAME} ${PRIMARY_TITLE}`, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: `${thread.second} #${SAME} ${SECOND_TITLE}`, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: `${thread.primary} #${SAME} ${SECOND_TITLE}`, exact: true })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: `${thread.second} #${SAME} ${PRIMARY_TITLE}`, exact: true })).toHaveCount(0);
});

test("Watch and Unlink on one repository's #7 leave the other repository's #7 alone", async ({ page }) => {
  const thread = await startThread();
  const chip = await openThread(page, thread.id);
  await expect(chip).toHaveText("PRs 2", { timeout: 30_000 });
  const dialog = await openChip(page, chip);
  const primaryLabel = `${thread.primary} #${SAME} ${PRIMARY_TITLE}`;
  const secondLabel = `${thread.second} #${SAME} ${SECOND_TITLE}`;

  const watched = page.waitForRequest((request) => request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${thread.id}/pulls/${SAME}/watch`);
  await rowFor(dialog, secondLabel).getByRole("switch", { name: "Watch" }).check();
  expect(new URL((await watched).url()).searchParams.get("repo_id")).toBe(secondRepoId);
  await expect.poll(async () => (await watchesOf(thread.id, secondRepoId)).map((row) => row.number)).toEqual([SAME]);
  expect((await watchesOf(thread.id)).map((row) => row.number)).toEqual([]);
  await expect(rowFor(dialog, primaryLabel).getByRole("switch", { name: "Watch" })).not.toBeChecked();

  const unlinked = page.waitForRequest((request) => request.method() === "DELETE" && new URL(request.url()).pathname === `/api/threads/${thread.id}/pulls/${SAME}`);
  await rowFor(dialog, primaryLabel).getByRole("button", { name: `Unlink #${SAME}` }).click();
  expect(new URL((await unlinked).url()).searchParams.has("repo_id")).toBe(false);
  await expect.poll(async () => [await links(thread.id), await links(thread.id, secondRepoId)]).toEqual([[], [SAME]]);
  // The second repository's row, its title and its watch are still there.
  await expect(dialog.getByRole("button", { name: secondLabel, exact: true })).toBeVisible();
  await expect(rowFor(dialog, secondLabel).getByRole("switch", { name: "Watch" })).toBeChecked();
  expect((await watchesOf(thread.id, secondRepoId)).map((row) => row.number)).toEqual([SAME]);
  // One link is left, so the chip reads its number, not a count.
  await expect(chip).toHaveText(`#${SAME}`);
});

async function openRow(page: Page, label: string, threadId: string): Promise<void> {
  const chip = await openThread(page, threadId);
  await expect(chip).toHaveText("PRs 2", { timeout: 30_000 });
  const dialog = await openChip(page, chip);
  await dialog.getByRole("button", { name: label, exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`#/pulls/[^/]+/${SAME}`));
}

test("opening the primary's #7 shows the primary's pull request", async ({ page }) => {
  const thread = await startThread();
  await openRow(page, `${thread.primary} #${SAME} ${PRIMARY_TITLE}`, thread.id);
  await expect(page.getByText(PRIMARY_TITLE, { exact: true }).first()).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText("seven-primary → main")).toBeVisible();
});

// KNOWN GAP (F70): the detail route is `#/pulls/<project>/<number>`, with no repository, and the detail reads
// `/api/projects/{id}/pulls/{number}`, which answers the project's own folder. The second repository's row therefore
// opens the primary's #7. `test.fail` keeps this run green while that holds and goes red once the row opens its own.
test("opening the second repository's #7 shows the second repository's pull request", async ({ page }) => {
  test.fail();
  const thread = await startThread();
  await openRow(page, `${thread.second} #${SAME} ${SECOND_TITLE}`, thread.id);
  await expect(page.getByText(SECOND_TITLE, { exact: true }).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("seven-second → main")).toBeVisible();
});
