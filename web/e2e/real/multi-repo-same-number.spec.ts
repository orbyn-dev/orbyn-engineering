import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { startProject, type PullFixture, type Service } from "./service";
import {
  linkPull,
  makeRepo,
  openPullChipDialog,
  openThreadPullChip,
  pullLinks,
  pullRowFor,
  pullWatches,
  trustRepository,
  type TaskFolder,
} from "./service/multiRepo";

/**
 * F70: two repositories of ONE project each have a pull request numbered #7, against a real `orbynd` with
 * `ORBYN_MULTI_REPO=1` and the stand-in `gh` (a fixture that names `repoDir` is answered only in that checkout).
 * The two pull requests differ in title, so a row told apart by its repository name can also be told apart by
 * what it says. No route, response or page state is mocked.
 *
 * Covered: the header list draws both as separate rows (repository name, number, own title); Watch and Unlink
 * on one repository's row send its own `repo_id` and leave the other repository's watch and link alone; and
 * opening each row shows that repository's own pull request (the address names it with `?repo=`, the reads with
 * `repo_id`; the project's own repository names neither).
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

let service: Service;
let projectId = "";
let secondRepoId = "";

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
const link = (threadId: string, repoId: string | undefined, number: number) => linkPull(service, threadId, repoId, number);
const links = (threadId: string, repoId?: string) => pullLinks(service, threadId, repoId);
const watchesOf = (threadId: string, repoId?: string) => pullWatches(service, threadId, repoId);
const openThread = (page: Page, threadId: string) => openThreadPullChip(page, service.page, threadId, WINDOW);
const openChip = openPullChipDialog;
const rowFor = pullRowFor;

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
  secondRepoId = (await trustRepository(service, projectId, makeRepo(run, "second-repo", { remote: secondRemote }))).id;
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

test("opening the second repository's #7 shows the second repository's pull request", async ({ page }) => {
  const thread = await startThread();
  await openRow(page, `${thread.second} #${SAME} ${SECOND_TITLE}`, thread.id);
  await expect(page).toHaveURL(new RegExp(`#/pulls/[^/]+/${SAME}\\?repo=${secondRepoId}$`));
  await expect(page.getByText(SECOND_TITLE, { exact: true }).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("seven-second → main")).toBeVisible();
});
