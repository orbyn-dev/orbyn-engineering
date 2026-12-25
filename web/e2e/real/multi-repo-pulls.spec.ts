import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { openPanelTab, startProject, type PullFixture, type Service } from "./service";

/**
 * F70: per-repository push and pull requests of a multi-repository thread, against a real `orbynd` with
 * `ORBYN_MULTI_REPO=1` and the stand-in `gh`.
 *
 * The thread works in two repositories, each with its own local bare `origin`, and each branch is committed
 * differently before the pages are read, so a push that went to the wrong repository would land a different
 * commit (or none) in the remote it was not asked about. The stand-in forge holds one open pull request for
 * the second repository's branch and one merged pull request for the primary.
 *
 * Reached here: the header Git menu's repository picker and its Push plan for the primary (no `repo_id`) and
 * for the second repository (`repo_id` on the request, and the branch in that repository's own remote); the
 * second repository's per-repository Git menu in Changes, which names its pull request's state word, offers
 * Review and Merge, and merges #7 with that repository's `repo_id` (the stand-in gh log has one `pr merge`, for
 * number 7 only); Review on that open pull request (`repo_id` on the review route, one approval at the forge); once it is
 * merged, Create pull request in that menu (`repo_id` in the git action, one `pr create` for the thread's branch); and
 * the Pull requests screen (`#/pulls`), picking the multi-repository project, filtering to the second repository in the
 * `Repository` menu, and opening its pull request detail with repository naming (`pull-detail-repo`).
 *
 * Not reached here: the header PR chip, its list and its Watch switch (covered in `multi-repo-pr-chip.spec.ts` and
 * unit tests).
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 900 };

const SECOND_PULL = 7;
const PRIMARY_PULL = 42;
const SECOND_PULL_TITLE = "Second repository pull";
const PRIMARY_PULL_TITLE = "Primary repository pull";

const fixtures: PullFixture[] = [
  {
    number: SECOND_PULL,
    title: SECOND_PULL_TITLE,
    // Patched to the thread's own branch once it exists; the stand-in keeps this pull request as the second
    // repository's, and it is the only open one, so a scoped refresh links it as that repository's branch's PR.
    headRefName: "main",
    baseRefName: "main",
    author: { login: "ada" },
  },
  {
    number: PRIMARY_PULL,
    title: PRIMARY_PULL_TITLE,
    headRefName: "feat-primary",
    baseRefName: "main",
    author: { login: "grace" },
    // Merged, so the scoped refresh for the second repository cannot find it among the open pull requests.
    state: "MERGED",
  },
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
interface ThreadRepoView {
  repo_id: string;
  name: string;
  branch: string;
  trusted: boolean;
  pull_request?: { number: number; title: string; state: string; head: string } | null;
}

let service: Service;
let projectId = "";
let secondRepoId = "";
let threadId = "";
let threadBranch = "";
let primaryName = "";
let secondName = "";
let primaryWorktree = "";
let secondWorktree = "";
let primaryRemote = "";
let secondRemote = "";
let primaryHead = "";
let secondHead = "";

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

/** The commit a bare repository's branch points at, or null while that branch does not exist there. */
function pushedAt(bare: string, branch: string): string | null {
  try {
    return git(bare, "rev-parse", "--verify", `refs/heads/${branch}`);
  } catch {
    return null;
  }
}

/** Writes one file, stages it and commits it, so the two thread branches hold different commits. */
function commit(path: string, message: string, file: string, text: string) {
  writeFileSync(join(path, file), text);
  git(path, "add", file);
  git(path, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", message);
}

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
  const found = view.repositories.find((entry) => entry.path === path);
  const repository = found ?? (await service.api<RepoRow>("POST", `/api/projects/${projectId}/repos/add-folder`, { path }));
  if (!repository.trusted) await service.api("POST", `/api/projects/${projectId}/repos/${encodeURIComponent(repository.id)}/trust`);
  return repository;
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ multiRepo: true, fakeEngines: true, forge: fixtures }));
  // The primary's fixture remote; the second repository gets one of its own below, so each push can be read
  // back from the remote it was meant for and from no other.
  primaryRemote = service.remote;
  const run = dirname(service.dataDir);
  secondRemote = join(run, "github.com/o/second.git");
  mkdirSync(dirname(secondRemote), { recursive: true });
  git(run, "init", "-q", "--bare", "-b", "main", secondRemote);

  const secondRepo = makeRepo(run, "second-repo", secondRemote);
  secondRepoId = (await trustRepository(secondRepo)).id;

  // One thread in both repositories: one task folder and one worktree per repository on the thread's branch.
  const thread = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repo-threads`, {
    repos: [{ repo_id: projectId, base_branch: "main" }, { repo_id: secondRepoId, base_branch: "main" }],
    engine: "codex",
    model: null,
    permission_mode: "supervised",
  });
  threadId = thread.id;
  const folder = await service.api<TaskFolder>("GET", `/api/threads/${threadId}/task-folder`);
  threadBranch = folder.branch;
  const primary = folder.repos.find((repo) => repo.repo_id === projectId);
  const second = folder.repos.find((repo) => repo.repo_id === secondRepoId);
  if (!primary || !second) throw new Error("The task folder is missing a repository.");
  primaryName = primary.name;
  secondName = second.name;
  primaryWorktree = join(folder.root, primaryName);
  secondWorktree = join(folder.root, secondName);
  expect(git(primaryWorktree, "rev-parse", "--abbrev-ref", "HEAD")).toBe(threadBranch);
  expect(git(secondWorktree, "rev-parse", "--abbrev-ref", "HEAD")).toBe(threadBranch);

  // Each thread branch moves differently, so the two pushes prove their own repository's commit was sent.
  commit(primaryWorktree, "Primary push", "primary-push.txt", "Only the primary thread branch has this.\n");
  commit(secondWorktree, "Second push", "second-push.txt", "Only the second thread branch has this.\n");
  primaryHead = git(primaryWorktree, "rev-parse", "HEAD");
  secondHead = git(secondWorktree, "rev-parse", "HEAD");

  // A pending change to each checkout's tracked README gives each repository its own group in Changes,
  // so its Git menu is drawn. It is uncommitted, and so is not part of either pushed branch.
  writeFileSync(join(primaryWorktree, "README.md"), "# Primary checkout, pending\n");
  writeFileSync(join(secondWorktree, "README.md"), "# Second checkout, pending\n");

  // The stand-in's second pull request is the second repository's branch's PR, and the real service links it
  // in the second repository through the same scoped refresh the page uses after a review or merge. The
  // primary's merged pull request is linked separately, so a menu that read another repository's links would
  // show #42 in the second repository's menu and fail the assertions below.
  service.ghEdit(SECOND_PULL, { headRefName: threadBranch, baseRefName: "main" });
  await service.api("POST", `/api/threads/${threadId}/pulls`, { number: PRIMARY_PULL });
  await service.api("POST", `/api/threads/${threadId}/pulls/refresh?repo_id=${encodeURIComponent(secondRepoId)}`);

  const repos = await service.api<ThreadRepoView[]>("GET", `/api/threads/${threadId}/repos`);
  const primaryRepo = repos.find((repo) => repo.repo_id === projectId);
  const secondRepoView = repos.find((repo) => repo.repo_id === secondRepoId);
  expect(secondRepoView?.pull_request).toMatchObject({ number: SECOND_PULL, title: SECOND_PULL_TITLE, state: "open", head: threadBranch });
  expect(primaryRepo?.pull_request).toMatchObject({ number: PRIMARY_PULL, title: PRIMARY_PULL_TITLE, state: "merged" });
  // Each repository's own links hold only its own pull request, so the later merge cannot pass on the other's.
  const primaryLinks = await service.api<{ number: number }[]>("GET", `/api/threads/${threadId}/pulls`);
  const secondLinks = await service.api<{ number: number }[]>("GET", `/api/threads/${threadId}/pulls?repo_id=${encodeURIComponent(secondRepoId)}`);
  expect(primaryLinks.map((pull) => pull.number)).toEqual([PRIMARY_PULL]);
  expect(secondLinks.map((pull) => pull.number)).toEqual([SECOND_PULL]);
});
test.afterAll(() => service.stop());

test("the header Git menu pushes the picked repository to its own remote, and the primary's push sends no repo_id", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  // Nothing has been pushed yet: both fixtures start with main only.
  expect(pushedAt(primaryRemote, threadBranch)).toBeNull();
  expect(pushedAt(secondRemote, threadBranch)).toBeNull();
  expect(primaryHead).not.toBe(secondHead);

  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible({ timeout: 30_000 });
  const header = page.locator("header.topbar");
  const gitButton = header.getByRole("button", { name: "Git", exact: true });
  await expect(gitButton).toBeVisible();
  await expect(header.getByRole("button", { name: `Repository: ${primaryName}`, exact: true })).toBeVisible({ timeout: 30_000 });

  // The primary is the default choice: its Push leaves repo_id out, and its own remote gets the branch.
  await gitButton.click();
  await page.getByRole("menu", { name: "Git actions" }).getByRole("menuitem", { name: "Push", exact: true }).click();
  const primaryDialog = page.getByRole("dialog", { name: "Push", exact: true });
  await expect(primaryDialog).toContainText(`Acts on ${primaryName} only.`);
  const primarySent = page.waitForRequest((request) => {
    return request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/git/action`;
  });
  await primaryDialog.getByRole("button", { name: "Push", exact: true }).click();
  const primaryRequest = await primarySent;
  expect(primaryRequest.postDataJSON()).toEqual({ push: true });
  await expect(primaryDialog.getByRole("list", { name: "Result" }).getByRole("img", { name: "Done" })).toBeVisible();
  await primaryDialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(primaryDialog).toHaveCount(0);
  expect(pushedAt(primaryRemote, threadBranch)).toBe(primaryHead);
  expect(pushedAt(secondRemote, threadBranch)).toBeNull();

  // Picking the second repository in the header's picker changes what the Git menu acts on. Its Push carries
  // that repository's repo_id, sets that repository's own remote, and leaves the primary's remote where it was.
  await header.getByRole("button", { name: /^Repository:/ }).click();
  await page.getByRole("menu", { name: "Repository" }).getByRole("menuitem", { name: secondName, exact: true }).click();
  await expect(header.getByRole("button", { name: `Repository: ${secondName}`, exact: true })).toBeVisible();
  await gitButton.click();
  const secondMenu = page.getByRole("menu", { name: "Git actions" });
  await expect(secondMenu.getByText(secondName, { exact: true })).toBeVisible();
  await secondMenu.getByRole("menuitem", { name: "Push", exact: true }).click();
  const secondDialog = page.getByRole("dialog", { name: "Push", exact: true });
  await expect(secondDialog).toContainText(`Acts on ${secondName} only.`);
  const secondSent = page.waitForRequest((request) => {
    return request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/git/action`;
  });
  await secondDialog.getByRole("button", { name: "Push", exact: true }).click();
  const secondRequest = await secondSent;
  expect(secondRequest.postDataJSON()).toEqual({ push: true, repo_id: secondRepoId });
  await expect(secondDialog.getByRole("list", { name: "Result" }).getByRole("img", { name: "Done" })).toBeVisible();
  await secondDialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(secondDialog).toHaveCount(0);

  // The second branch is in the second remote only; the primary remote still holds the primary's own commit.
  expect(pushedAt(secondRemote, threadBranch)).toBe(secondHead);
  expect(pushedAt(primaryRemote, threadBranch)).toBe(primaryHead);
  expect(pushedAt(secondRemote, threadBranch)).not.toBe(primaryHead);
});

test("Review in the second repository's Git menu reviews that repository's pull request with its repo_id", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/threads/${threadId}`);
  const panel = await openPanelTab(page, "Diff");
  const group = panel.getByRole("group", { name: `${secondName} changes`, exact: true });
  await expect(group).toBeVisible({ timeout: 30_000 });
  await group.getByRole("button", { name: `Git actions for ${secondName}`, exact: true }).click();
  await page.getByRole("menu", { name: `Git menu for ${secondName}`, exact: true }).getByRole("menuitem", { name: /^Review/ }).click();
  const dialog = page.getByRole("dialog", { name: `Review pull request #${SECOND_PULL} in ${secondName}`, exact: true });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(`Reviews pull request #${SECOND_PULL} in ${secondName} only.`);
  await dialog.getByRole("textbox", { name: "Note" }).fill("Looks right.");
  const sent = page.waitForRequest((request) => request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/pulls/${SECOND_PULL}/review`);
  const answered = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${threadId}/pulls/${SECOND_PULL}/review`);
  await dialog.getByRole("button", { name: "Submit review", exact: true }).click();
  const request = await sent;
  expect(new URL(request.url()).searchParams.get("repo_id")).toBe(secondRepoId);
  expect(request.postDataJSON()).toMatchObject({ event: "approve", body: "Looks right." });
  expect((await answered).status()).toBeLessThan(300);
  await expect(dialog).toHaveCount(0);
  // The stand-in forge saw one review, an approval with that note, on the second repository's pull request only.
  const reviews = service.ghCalls().filter((call) => call[0] === "api" && call[2] === "POST" && call[3]?.endsWith("/reviews"));
  expect(reviews.map((call) => call[3])).toEqual([`repos/{owner}/{repo}/pulls/${SECOND_PULL}/reviews`]);
  expect(service.ghPull(SECOND_PULL).submitted).toEqual({ commit_id: "aaaaaaa", event: "APPROVE", body: "Looks right.", comments: [] });
  expect(service.ghPull(PRIMARY_PULL).submitted).toBeUndefined();
});

test("the second repository's Git menu names its open pull request and merges it with that repository's repo_id", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/threads/${threadId}`);
  const panel = await openPanelTab(page, "Diff");

  // The primary's own group shows the primary's merged pull request, not the second repository's open one.
  const primaryGroup = panel.getByRole("group", { name: `${primaryName} changes`, exact: true });
  await expect(primaryGroup).toBeVisible({ timeout: 30_000 });
  await primaryGroup.getByRole("button", { name: `Git actions for ${primaryName}`, exact: true }).click();
  const primaryMenu = page.getByRole("menu", { name: `Git menu for ${primaryName}`, exact: true });
  await expect(primaryMenu.getByRole("menuitem", { name: new RegExp(`Pull request #${PRIMARY_PULL}`) })).toContainText("Merged");
  await expect(primaryMenu.getByRole("menuitem", { name: /^Merge/ })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(primaryMenu).toHaveCount(0);

  // The second repository's menu names its own pull request — the state word, Review and Merge — and not the
  // primary's number.
  const secondGroup = panel.getByRole("group", { name: `${secondName} changes`, exact: true });
  await expect(secondGroup).toBeVisible({ timeout: 30_000 });
  await secondGroup.getByRole("button", { name: `Git actions for ${secondName}`, exact: true }).click();
  const menu = page.getByRole("menu", { name: `Git menu for ${secondName}`, exact: true });
  await expect(menu).toContainText(`${secondName} · ${threadBranch}`);
  const pull = menu.getByRole("menuitem", { name: new RegExp(`Pull request #${SECOND_PULL}`) });
  await expect(pull).toBeVisible();
  await expect(pull).toBeDisabled();
  await expect(pull).toContainText("Open");
  const review = menu.getByRole("menuitem", { name: /^Review/ });
  const merge = menu.getByRole("menuitem", { name: /^Merge/ });
  await expect(review).toBeEnabled();
  await expect(merge).toBeEnabled();
  await expect(menu.getByRole("menuitem", { name: new RegExp(`#${PRIMARY_PULL}`) })).toHaveCount(0);

  // Merge writes the thread's pull request route scoped to the second repository, and the service asks the
  // stand-in forge for #7 only.
  await merge.click();
  const dialog = page.getByRole("dialog", { name: `Merge pull request #${SECOND_PULL} in ${secondName}`, exact: true });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(`Merges now, in ${secondName} only.`);
  const sent = page.waitForRequest((request) => {
    const url = new URL(request.url());
    return request.method() === "POST" && url.pathname.startsWith(`/api/threads/${threadId}/pulls/`) && url.pathname.endsWith("/merge");
  });
  const answered = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return response.request().method() === "POST" && url.pathname.startsWith(`/api/threads/${threadId}/pulls/`) && url.pathname.endsWith("/merge");
  });
  await dialog.getByRole("button", { name: "Merge", exact: true }).click();
  const request = await sent;
  expect(new URL(request.url()).pathname).toBe(`/api/threads/${threadId}/pulls/${SECOND_PULL}/merge`);
  expect(new URL(request.url()).searchParams.get("repo_id")).toBe(secondRepoId);
  expect(request.postDataJSON()).toMatchObject({ method: "squash", auto: false, delete_branch: false, strip_credits: false });
  const response = await answered;
  expect(response.status()).toBe(202);
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => service.ghPull(SECOND_PULL).state).toBe("MERGED");

  const merges = service.ghCalls().filter((call) => call[0] === "pr" && call[1] === "merge");
  expect(merges.map((call) => call[2])).toEqual([String(SECOND_PULL)]);

  // The service kept the merge in the second repository's links, not the primary's.
  const repos = await service.api<ThreadRepoView[]>("GET", `/api/threads/${threadId}/repos`);
  expect(repos.find((repo) => repo.repo_id === secondRepoId)?.pull_request).toMatchObject({ number: SECOND_PULL, state: "merged" });
  expect(repos.find((repo) => repo.repo_id === projectId)?.pull_request).toMatchObject({ number: PRIMARY_PULL, state: "merged" });
});

test("Create pull request in the second repository's Git menu opens one there with its repo_id once its last pull request is merged", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/threads/${threadId}`);
  const panel = await openPanelTab(page, "Diff");
  const group = panel.getByRole("group", { name: `${secondName} changes`, exact: true });
  await expect(group).toBeVisible({ timeout: 30_000 });
  await group.getByRole("button", { name: `Git actions for ${secondName}`, exact: true }).click();
  const menu = page.getByRole("menu", { name: `Git menu for ${secondName}`, exact: true });
  // The merged pull request is still named, but only a Create is offered now, not Review or Merge.
  await expect(menu.getByRole("menuitem", { name: new RegExp(`Pull request #${SECOND_PULL}`) })).toContainText("Merged");
  await expect(menu.getByRole("menuitem", { name: /^(Review|Merge)/ })).toHaveCount(0);
  const before = service.ghCalls().filter((call) => call[0] === "pr" && call[1] === "create").length;
  await menu.getByRole("menuitem", { name: /^Create pull request/ }).click();
  const dialog = page.getByRole("dialog", { name: `Create a pull request for ${secondName}`, exact: true });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("textbox", { name: "Title" }).fill("Second repository follow-up");
  const sent = page.waitForRequest((request) => request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/git/action`);
  const answered = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${threadId}/git/action`);
  const refreshed = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === `/api/threads/${threadId}/repos`);
  await dialog.getByRole("button", { name: "Create pull request", exact: true }).click();
  const body = (await sent).postDataJSON() as Record<string, unknown>;
  expect(body.repo_id).toBe(secondRepoId);
  expect(JSON.stringify(body)).toContain("Second repository follow-up");
  const response = await answered;
  expect(response.status()).toBe(200);
  const result = (await response.json()) as { phases: { name: string; ok: boolean }[] };
  expect(result.phases.some((phase) => phase.name === "pull_request" && phase.ok)).toBe(true);
  expect(result.phases.every((phase) => phase.ok)).toBe(true);
  await expect(dialog).toHaveCount(0);
  expect((await refreshed).status()).toBe(200);
  await expect.poll(() => service.ghCalls().filter((call) => call[0] === "pr" && call[1] === "create").length).toBe(before + 1);
  const created = service.ghCalls().filter((call) => call[0] === "pr" && call[1] === "create").at(-1) ?? [];
  expect(created).toContain("Second repository follow-up");
  expect(created[created.indexOf("--head") + 1]).toBe(threadBranch);

  const repos = await service.api<ThreadRepoView[]>("GET", `/api/threads/${threadId}/repos`);
  const createdPull = repos.find((repo) => repo.repo_id === secondRepoId)?.pull_request;
  expect(createdPull).toMatchObject({ title: "Second repository follow-up", state: "open", head: threadBranch });
  if (!createdPull) throw new Error("Expected a created pull request on the second repository.");
  expect(createdPull.number).not.toBe(SECOND_PULL);
  expect(repos.find((repo) => repo.repo_id === projectId)?.pull_request).toMatchObject({ number: PRIMARY_PULL, state: "merged" });

  await group.getByRole("button", { name: `Git actions for ${secondName}`, exact: true }).click();
  const updatedMenu = page.getByRole("menu", { name: `Git menu for ${secondName}`, exact: true });
  await expect(updatedMenu.getByRole("menuitem", { name: new RegExp(`Pull request #${createdPull.number}`) })).toContainText("Open");
  await expect(updatedMenu.getByRole("menuitem", { name: /^Create pull request/ })).toHaveCount(0);
});

const escapeRegExp = (value: string) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

test("the Pull requests screen filters a multi-repository project by Repository and opens the second repository's pull request with repository naming", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const repos = await service.api<ThreadRepoView[]>("GET", `/api/threads/${threadId}/repos`);
  const openPull = repos.find((repo) => repo.repo_id === secondRepoId)?.pull_request;
  if (!openPull || openPull.state !== "open") {
    throw new Error("Expected an open pull request on the second repository from the previous test.");
  }

  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "More review options" }).click();
  await page.getByRole("menuitem", { name: "Table view" }).click();
  await expect(page.getByRole("heading", { name: "Pull requests", exact: true })).toBeVisible({ timeout: 30_000 });

  await page.getByRole("button", { name: "All projects", exact: true }).click();
  const projectMenu = page.getByRole("menu", { name: "Project", exact: true });
  await expect(projectMenu).toBeVisible();
  const projectItem = projectMenu.getByRole("menuitemradio", { name: new RegExp(`^${escapeRegExp(primaryName)}`) });
  await expect(projectItem).toBeVisible({ timeout: 30_000 });
  await projectItem.click();

  const repoBtn = page.getByRole("button", { name: "All repositories", exact: true });
  await expect(repoBtn).toBeVisible({ timeout: 30_000 });
  await repoBtn.click();
  const repoMenu = page.getByRole("menu", { name: "Repository", exact: true });
  await expect(repoMenu).toBeVisible();
  await repoMenu.getByRole("menuitemradio", { name: new RegExp(`^${escapeRegExp(secondName)}`) }).click();
  await expect(page.getByRole("button", { name: secondName, exact: true })).toBeVisible();

  const row = page.locator("ul.pull-rows > li").filter({ hasText: openPull.title });
  await expect(row).toHaveCount(1, { timeout: 30_000 });
  const meta = row.locator(".pull-row-meta");
  await expect(meta).toHaveText(new RegExp(`^#${openPull.number} · ${escapeRegExp(threadBranch)} · [^·]+$`));
  await expect(meta).not.toContainText(secondName);

  await row.locator(".pull-open").click();
  await expect(page.locator(".pull-sub")).toContainText(`#${openPull.number} · ${secondName}`, { timeout: 30_000 });
  const statusRepo = page.locator(".pull-status .pull-kv").filter({ hasText: "Repository" });
  await expect(statusRepo).toContainText(secondName);
  await expect(page.locator(".pull-merge-hint")).toContainText(
    `Merge and Review act on ${secondName} only; the other repositories\u2019 pull requests in this thread are not touched.`,
  );
});

function installStandInGlab(binDir: string): void {
  const script = `#!/usr/bin/env node
const args = process.argv.slice(2);
const second = process.cwd().includes("lab-second");
const title = second ? "Lab second PR" : "Lab primary PR";
const mr = {
  iid: 7,
  title,
  web_url: "https://gitlab.com/o/lab/-/merge_requests/7",
  state: "opened",
  source_branch: second ? "feat-lab-second" : "feat-lab-primary",
  target_branch: "main",
  author: { username: "ada" },
  description: "GitLab merge request",
  sha: "abc123",
  diff_refs: { base_sha: "def456" },
  changes_count: "2",
  detailed_merge_status: "mergeable",
};
if (args[0] === "--version") {
  console.log("glab version 1.40.0");
} else if (args[0] === "auth" && args[1] === "status") {
  console.error("Logged in to gitlab.com as ada");
} else if (args[0] === "mr" && args[1] === "list") {
  console.log(JSON.stringify([mr]));
} else if (args[0] === "mr" && args[1] === "view") {
  console.log(JSON.stringify(mr));
} else if (args[0] === "label" && args[1] === "list") {
  console.log("[]");
} else if (args[0] === "api") {
  const joined = args.join(" ");
  if (joined === "api user") {
    console.log(JSON.stringify({ username: "ada" }));
  } else if (joined.includes("/diffs")) {
    console.log(JSON.stringify([
      { new_path: "src/shared.ts", old_path: "src/shared.ts", diff: "@@ -1 +1 @@\\n-old\\n+new" },
      { new_path: "src/other.ts", old_path: "src/other.ts", diff: "@@ -1 +1 @@\\n-a\\n+b" },
    ]));
  } else {
    console.log("[]");
  }
} else {
  console.log("[]");
}
`;
  const target = join(binDir, process.platform === "win32" ? "glab.mjs" : "glab");
  writeFileSync(target, script, { mode: 0o755 });
  if (process.platform !== "win32") chmodSync(target, 0o755);
}

function makeRemoteRepo(parent: string, name: string, remote: string): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  git(path, "init", "-q", "-b", "main");
  git(path, "add", ".");
  git(path, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First");
  git(path, "remote", "add", "origin", remote);
  return path;
}

test("non-GitHub pull requests keep viewed marks per repository across reloads", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  installStandInGlab(service.binDir);

  const run = dirname(service.dataDir);
  const labPrimaryPath = makeRemoteRepo(run, "lab-primary", "https://gitlab.com/o/lab-primary.git");
  const labSecondPath = makeRemoteRepo(run, "lab-second", "https://gitlab.com/o/lab-second.git");
  const labProject = await service.api<{ id: string }>("POST", "/api/projects/add", { path: labPrimaryPath });
  await service.api("POST", `/api/projects/${labProject.id}/trust`);
  const labSecond = await service.api<RepoRow>("POST", `/api/projects/${labProject.id}/repos/add-folder`, { path: labSecondPath });
  await service.api("POST", `/api/projects/${labProject.id}/repos/${encodeURIComponent(labSecond.id)}/trust`);

  // Second repository's #7: mark src/shared.ts viewed and confirm ?repo_id= is sent and persisted across reload.
  await page.goto(`${service.page}#/pulls/${encodeURIComponent(labProject.id)}/7?repo=${encodeURIComponent(labSecond.id)}`);
  const secondArticle = page.getByRole("article", { name: "Lab second PR" });
  await expect(secondArticle).toBeVisible({ timeout: 30_000 });
  await secondArticle.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(secondArticle.getByRole("status")).toHaveText("0 of 2 files viewed");

  const markSecondReq = page.waitForRequest(
    (request) => request.method() === "POST" && new URL(request.url()).pathname === `/api/projects/${labProject.id}/pulls/7/viewed`,
  );
  const markSecondRes = page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${labProject.id}/pulls/7/viewed`,
  );
  await secondArticle.getByRole("checkbox", { name: "Viewed src/shared.ts" }).click();
  const secondReq = await markSecondReq;
  expect(new URL(secondReq.url()).searchParams.get("repo_id")).toBe(labSecond.id);
  expect(secondReq.postDataJSON()).toEqual({ paths: ["src/shared.ts"], viewed: true });
  expect((await markSecondRes).status()).toBe(204);
  await expect(secondArticle.getByRole("status")).toHaveText("1 of 2 files viewed");

  await page.reload();
  const reloadedSecond = page.getByRole("article", { name: "Lab second PR" });
  await expect(reloadedSecond).toBeVisible({ timeout: 30_000 });
  await reloadedSecond.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(reloadedSecond.getByRole("status")).toHaveText("1 of 2 files viewed");
  await expect(reloadedSecond.getByRole("checkbox", { name: "Viewed src/shared.ts" })).toBeChecked();

  // Primary repository's #7 has no viewed marks yet; marking src/other.ts omits repo_id and leaves the second repo alone.
  await page.goto(`${service.page}#/pulls/${encodeURIComponent(labProject.id)}/7`);
  const primaryArticle = page.getByRole("article", { name: "Lab primary PR" });
  await expect(primaryArticle).toBeVisible({ timeout: 30_000 });
  await primaryArticle.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(primaryArticle.getByRole("status")).toHaveText("0 of 2 files viewed");
  await expect(primaryArticle.getByRole("checkbox", { name: "Viewed src/shared.ts" })).not.toBeChecked();

  const markPrimaryReq = page.waitForRequest(
    (request) => request.method() === "POST" && new URL(request.url()).pathname === `/api/projects/${labProject.id}/pulls/7/viewed`,
  );
  const markPrimaryRes = page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${labProject.id}/pulls/7/viewed`,
  );
  await primaryArticle.getByRole("checkbox", { name: "Viewed src/other.ts" }).click();
  const primaryReq = await markPrimaryReq;
  expect(new URL(primaryReq.url()).searchParams.get("repo_id")).toBeNull();
  expect(primaryReq.postDataJSON()).toEqual({ paths: ["src/other.ts"], viewed: true });
  expect((await markPrimaryRes).status()).toBe(204);
  await expect(primaryArticle.getByRole("status")).toHaveText("1 of 2 files viewed");

  // Reopening the second repository's #7 shows only its own mark and unmarking leaves the primary's mark intact.
  await page.goto(`${service.page}#/pulls/${encodeURIComponent(labProject.id)}/7?repo=${encodeURIComponent(labSecond.id)}`);
  const secondAgain = page.getByRole("article", { name: "Lab second PR" });
  await expect(secondAgain).toBeVisible({ timeout: 30_000 });
  await secondAgain.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(secondAgain.getByRole("status")).toHaveText("1 of 2 files viewed");
  await expect(secondAgain.getByRole("checkbox", { name: "Viewed src/shared.ts" })).toBeChecked();
  await expect(secondAgain.getByRole("checkbox", { name: "Viewed src/other.ts" })).not.toBeChecked();

  const unmarkSecondRes = page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${labProject.id}/pulls/7/viewed`,
  );
  await secondAgain.getByRole("checkbox", { name: "Viewed src/shared.ts" }).click();
  expect((await unmarkSecondRes).status()).toBe(204);
  await expect(secondAgain.getByRole("status")).toHaveText("0 of 2 files viewed");

  await page.goto(`${service.page}#/pulls/${encodeURIComponent(labProject.id)}/7`);
  const primaryAgain = page.getByRole("article", { name: "Lab primary PR" });
  await expect(primaryAgain).toBeVisible({ timeout: 30_000 });
  await primaryAgain.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(primaryAgain.getByRole("status")).toHaveText("1 of 2 files viewed");
  await expect(primaryAgain.getByRole("checkbox", { name: "Viewed src/other.ts" })).toBeChecked();
});
