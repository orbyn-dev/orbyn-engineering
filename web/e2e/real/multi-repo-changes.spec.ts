import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { openPanelTab, send, settled, startProject, type Service } from "./service";

/**
 * F70 / #1570 / #1055: a multi-repository thread's Changes panel shows each repository's OWN diff through the real service.
 *
 * The Changes read is `GET /api/threads/{id}/diff?repo_id=`, one repository per read (#1568): the panel reads once per trusted
 * repository and groups the files by the repository each came from. This runs a real `orbynd` with ORBYN_MULTI_REPO=1 and a
 * thread in two repositories whose same-named file says something different and has a different number of changed lines in each.
 * It opens Changes, picks the second repository's changed file and checks that file's patch, list row and summary are that
 * repository's, then the primary's different ones. The `files?repo_id=` file-read evidence (#1001/#1562) is asserted too, so the
 * file routing keeps passing beside the diff routing this spec covers.
 *
 * The last two tests cover what the issues recorded as checked against mocks only. A run in two repositories is snapshotted in
 * each worktree, so the turn picker's totals are the sum over the thread's trusted repositories rather than the primary's alone
 * (#1055), and a repository at `ThreadRepo.files`'s 200-file cap says "200 shown" on its header while one below it says nothing.
 * The turn test runs before the cap test, which leaves 200-odd changed files in both worktrees; the two tests before it only read
 * the state the fixture set up.
 */

test.setTimeout(60_000);

/** Working-tree copies, cut from each repository's committed base ("# primary base" / "# second base"), so both are modifications. */
const PRIMARY_TEXT = "# Primary checkout\n\nOnly the primary repository says this.\n";
const SECOND_TEXT = "# Second checkout\n\nThis is the second repository's own change.\nAnd it has a second line.\n";
/** `git diff main` counts of the two edits above: different, so a summary cannot pass by naming the other repository's change. */
const PRIMARY_COUNTS = "+3 −1";
const SECOND_COUNTS = "+4 −1";

interface RepoRow {
  id: string;
  name: string;
  path: string;
  trusted: boolean;
}
interface TaskFolder {
  root: string;
  branch: string;
  repos: { repo_id: string; name: string; branch: string; trusted: boolean }[];
}
interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  ignored: boolean;
}
interface FileContent {
  content: string;
  revision: string;
}
interface DiffFile {
  path: string;
  status: string;
  additions: number;
  deletions: number;
  patch: string;
  repo_id?: string;
}

let service: Service;
let projectId = "";
let secondRepo = "";
let secondRepoId = "";
let threadId = "";
let primaryName = "";
let secondName = "";
let primaryWorktree = "";
let secondWorktree = "";
let threadBranch = "";

/** A real Git repository with one commit on main, beside the fixture project, holding the same-named file the primary also has. */
function makeRepo(parent: string, name: string): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "notes.txt"), "# second base\n");
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First"]]) {
    execFileSync("git", args, { cwd: path, stdio: "ignore" });
  }
  return path;
}

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });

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
  // The same-named file is in both repositories before the thread is cut, so each worktree starts with it and the person's change
  // is a modification in each. The primary's copy is committed, since the fixture project is already a repository.
  writeFileSync(join(service.repo, "notes.txt"), "# primary base\n");
  git(service.repo, "add", "notes.txt");
  git(service.repo, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "A same-named file");
  secondRepo = makeRepo(dirname(service.dataDir), "second-repo");
  secondRepoId = (await trustRepository(secondRepo)).id;

  // One thread in both repositories: one task folder, one worktree per repository on the thread's branch.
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

  // The same file now says something different in each checkout, with a different number of added lines.
  writeFileSync(join(primaryWorktree, "notes.txt"), PRIMARY_TEXT);
  writeFileSync(join(secondWorktree, "notes.txt"), SECOND_TEXT);
});
test.afterAll(() => service.stop());

const query = (repoId: string | undefined) => (repoId === undefined ? "" : `&repo_id=${encodeURIComponent(repoId)}`);

test("the diff read answers one repository at a time, and the file reads keep taking repo_id", async () => {
  const diff = (repoId?: string) =>
    service.api<DiffFile[]>("GET", `/api/threads/${threadId}/diff?scope=worktree${query(repoId)}`);

  // No repo_id is the primary repository; its own id is the same read, unlike the second repository's.
  const primary = await diff();
  const second = await diff(secondRepoId);
  expect(primary.map((file) => [file.path, file.repo_id])).toEqual([["notes.txt", projectId]]);
  expect(second.map((file) => [file.path, file.repo_id])).toEqual([["notes.txt", secondRepoId]]);
  expect(primary[0]?.patch).toContain("Only the primary repository says this.");
  expect(primary[0]?.patch).not.toContain("second repository");
  expect(second[0]?.patch).toContain("This is the second repository's own change.");
  expect(second[0]?.patch).not.toContain("primary repository");
  // The summary differs too, so a row or header that shows the other repository's counts is caught.
  expect([primary[0]?.additions, primary[0]?.deletions]).toEqual([3, 1]);
  expect([second[0]?.additions, second[0]?.deletions]).toEqual([4, 1]);
  expect(await diff(projectId)).toEqual(primary);

  // A repository that is not the thread's is refused, so the parameter selects a repository rather than being ignored.
  const refusedDiff = await diff("not-a-repository").catch((error: unknown) => String(error));
  expect(refusedDiff).toContain("404");

  // The existing file-read evidence (#1001/#1562) still passes: the tree and the content read take repo_id and answer that
  // repository's bytes, and the primary is what leaving repo_id out means.
  const paths = async (repoId?: string) =>
    (await service.api<FileEntry[]>("GET", `/api/threads/${threadId}/files${repoId === undefined ? "" : `?repo_id=${encodeURIComponent(repoId)}`}`)).map((entry) => entry.path);
  const content = (repoId?: string) =>
    service.api<FileContent>("GET", `/api/threads/${threadId}/files/content?path=notes.txt${query(repoId)}`);
  expect(await paths(secondRepoId)).toContain("notes.txt");
  expect(await paths()).toContain("notes.txt");
  expect((await content(secondRepoId)).content).toBe(SECOND_TEXT);
  expect((await content(projectId)).content).toBe(PRIMARY_TEXT);
  expect((await content()).content).toBe(PRIMARY_TEXT);
  const refusedRead = await content("not-a-repository").catch((error: unknown) => String(error));
  expect(refusedRead).toContain("404");
});

test("Changes groups the two repositories and shows the picked repository's own diff", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  const panel = await openPanelTab(page, "Diff");
  const list = panel.getByRole("group", { name: "Changed files" });
  // One group per repository, in the thread's order, named with that repository's name.
  const primaryGroup = list.getByRole("group", { name: `${primaryName} changes` });
  const secondGroup = list.getByRole("group", { name: `${secondName} changes` });
  await expect(primaryGroup).toBeVisible();
  await expect(secondGroup).toBeVisible();
  // Each group's header names the thread's branch and sums up that repository's own change.
  await expect(primaryGroup.locator(".fl-repo-head")).toContainText(primaryName);
  await expect(secondGroup.locator(".fl-repo-head")).toContainText(secondName);
  for (const group of [primaryGroup, secondGroup]) await expect(group.locator(".fl-repo-head")).toContainText(threadBranch);
  await expect(primaryGroup.locator(".fl-repo-head .num")).toHaveText(PRIMARY_COUNTS);
  await expect(secondGroup.locator(".fl-repo-head .num")).toHaveText(SECOND_COUNTS);

  // Each group has its own row for the same-named changed file, and the rows do not share one summary.
  const row = (group: typeof primaryGroup) => group.getByRole("button", { name: /^Modified notes\.txt/ });
  const primaryRow = row(primaryGroup);
  const secondRow = row(secondGroup);
  await expect(primaryRow).toHaveCount(1);
  await expect(secondRow).toHaveCount(1);
  await expect(primaryRow.locator(".num")).toHaveText(PRIMARY_COUNTS);
  await expect(secondRow.locator(".num")).toHaveText(SECOND_COUNTS);

  // The file on show starts as the primary repository's: its header names the repository and the patch is its own.
  const view = page.locator("[data-diff-file='notes.txt']");
  await expect(view).toBeVisible();
  await expect(view.locator(".repo-pill")).toHaveText(primaryName);
  await expect(view.locator(".fh2 .num")).toHaveText(PRIMARY_COUNTS);
  // A diff line is drawn with a hidden "Added:"/"Removed:" marker, so the line is matched by its text, not exactly.
  await expect(view.getByText("Only the primary repository says this.")).toBeVisible();
  await expect(view.getByText("This is the second repository's own change.")).toHaveCount(0);

  // Picking the second repository's row shows THAT repository's diff: its name on the file line, its patch and its summary.
  await secondRow.click();
  await expect(view.locator(".repo-pill")).toHaveText(secondName);
  await expect(view.locator(".fh2 .num")).toHaveText(SECOND_COUNTS);
  await expect(view.getByText("This is the second repository's own change.")).toBeVisible();
  await expect(view.getByText("And it has a second line.")).toBeVisible();
  await expect(view.getByText("Only the primary repository says this.")).toHaveCount(0);

  // Picking the primary's row again returns to its different patch and summary.
  await primaryRow.click();
  await expect(view.locator(".repo-pill")).toHaveText(primaryName);
  await expect(view.locator(".fh2 .num")).toHaveText(PRIMARY_COUNTS);
  await expect(view.getByText("Only the primary repository says this.")).toBeVisible();
  await expect(view.getByText("This is the second repository's own change.")).toHaveCount(0);
});

/**
 * The turn's two files, one in each repository, with counts that differ: the primary's is +1 and the second repository's is +3,
 * so a row summing both says +4 — the primary's alone would be +1 and the second's alone +3.
 */
const TURN_PRIMARY_TEXT = "one\n";
const TURN_SECOND_TEXT = "one\ntwo\nthree\n";

test("a turn's totals sum both repositories, from the checkpoint each one keeps", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);

  // `[approve]` pauses the fake engine at the approval card: the run's start checkpoint is taken in every worktree before it
  // waits, so what this test writes next is what the run changed by the time its end checkpoints are taken.
  await send(page, "[approve] change both repositories");
  await expect(page.getByRole("button", { name: "Allow", exact: true })).toBeVisible({ timeout: 30_000 });
  writeFileSync(join(primaryWorktree, "turn-primary.txt"), TURN_PRIMARY_TEXT);
  writeFileSync(join(secondWorktree, "turn-second.txt"), TURN_SECOND_TEXT);
  await page.getByRole("button", { name: "Allow", exact: true }).click();
  await settled(service, threadId);

  // What #1060 recorded as unknown, answered against the service: the run keeps a checkpoint in the second repository too, so that
  // repository's turn read answers its own file instead of `404 not_found` because the task folder is not a checkout.
  const checkpoints = await service.api<{ run_id: string; start: string; end: string | null }[]>("GET", `/api/threads/${threadId}/checkpoints`);
  const turn = checkpoints.at(-1);
  if (!turn) throw new Error("The run kept no checkpoint.");
  expect(turn.end).not.toBeNull();
  const counts = (files: DiffFile[]) => files.map((file) => [file.path, file.additions, file.deletions]);
  const primaryTurn = await service.api<DiffFile[]>("GET", `/api/threads/${threadId}/diff?scope=turn&run=${turn.run_id}`);
  const secondTurn = await service.api<DiffFile[]>("GET", `/api/threads/${threadId}/diff?scope=turn&run=${turn.run_id}${query(secondRepoId)}`);
  expect(counts(primaryTurn)).toEqual([["turn-primary.txt", 1, 0]]);
  expect(counts(secondTurn)).toEqual([["turn-second.txt", 3, 0]]);

  // The turn picker's one row is the sum of those two reads and names no repository as uncounted: +4 across 2 files, which counts
  // a change in the second repository, where the primary's own figures are +1 across 1 file.
  const panel = await openPanelTab(page, "Diff");
  const scope = panel.getByRole("button", { name: /^Scope: / });
  await expect(scope).toBeVisible();
  await scope.click();
  await page.getByRole("menuitem", { name: "Turn", exact: true }).click();
  const rows = page.getByRole("menu", { name: "Turn" }).getByRole("menuitem");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("+4 −0 · 2 files");
  await expect(rows.first()).not.toContainText("not counted");
});

/**
 * `count` changed files in one worktree, in the service's terms: `ThreadRepo.files` is cut from `git diff --numstat HEAD`, which
 * counts a staged addition, while `notes.txt` stays unstaged so the repository keeps a row in the Changes list beside its header.
 */
function stageChanges(worktree: string, prefix: string, count: number) {
  for (let n = 1; n <= count; n += 1) writeFileSync(join(worktree, `${prefix}-${String(n).padStart(3, "0")}.txt`), "x\n");
  git(worktree, "add", `${prefix}-*.txt`);
}

test("a repository at the 200-file cap says 200 shown, and one below it says nothing", async ({ page }) => {
  // 206 and 199 changed files: notes.txt, modified since beforeAll, plus the staged ones.
  stageChanges(secondWorktree, "cap-second", 205);
  stageChanges(primaryWorktree, "cap-primary", 198);
  const repos = await service.api<{ repo_id: string; files: string[] | null }[]>("GET", `/api/threads/${threadId}/repos`);
  expect(repos.find((repo) => repo.repo_id === projectId)?.files).toHaveLength(199);
  expect(repos.find((repo) => repo.repo_id === secondRepoId)?.files).toHaveLength(200);

  // The list draws one page of rows and Show more files draws the rest, and the groups are built from the rows drawn: the first
  // page is all primary rows here, so the second repository's group (and its header's note) comes with the rest of the rows. The
  // service's reads take a few seconds on a freshly started service, so these waits are longer than a row's.
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  const list = (await openPanelTab(page, "Diff")).getByRole("group", { name: "Changed files" });
  const more = list.getByRole("button", { name: /^Show \d+ more files?$/ });
  await expect(more).toBeVisible({ timeout: 30_000 });
  await more.click();

  // The repository at the cap says so quietly on its header, and the title names the service's cap rather than a guess at the list,
  // because the figure is the one the service reported and a list this long may be cut short.
  const secondGroup = list.getByRole("group", { name: `${secondName} changes` });
  await expect(secondGroup).toBeVisible({ timeout: 30_000 });
  const note = secondGroup.locator(".fl-repo-head .fl-cap");
  await expect(note).toHaveText("200 shown");
  await expect(note).toHaveAttribute("title", "The service lists at most 200 files for a repository.");

  // The repository below the cap draws no note, so the header says it only at the service's cut and not for any long list.
  const primaryGroup = list.getByRole("group", { name: `${primaryName} changes` });
  await expect(primaryGroup).toBeVisible();
  await expect(primaryGroup.locator(".fl-cap")).toHaveCount(0);
});
