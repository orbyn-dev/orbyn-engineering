import { expect, test, type Locator, type Page, type Request } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { startProject, type PullFixture, type Service } from "./service";

/**
 * F70 / #2055: the header pull request chip of a thread that works in TWO repositories, against a real
 * `orbynd` with `ORBYN_MULTI_REPO=1` and the stand-in `gh`. No route, response or page state is mocked.
 *
 * Setup follows multi-repo-pulls.spec.ts: `startProject({ multiRepo: true, forge })` gives the primary
 * repository and its own bare remote, and a second real repository gets its own bare remote and is
 * registered and trusted through the service's routes. Each test starts its own repo thread, so the
 * three multi-repository tests share no links or watches.
 *
 * The stand-in holds one pull fixture per number, not one per repository: `gh pr view <n>` ignores the
 * working directory. The service, though, stores a link per (thread, repository), so both repositories
 * link the SAME #31, which is the case the chip must keep apart. The primary also links #32, so the
 * chip's "PRs 3" can only be the sum of the two repositories' lists, not one list read twice.
 *
 * Clause (6), the per-repository "Couldn’t read …’s pull requests." line, runs through the stand-in
 * `gh`'s `viewErrors` knob: a refresh reads each linked pull with `gh pr view`, so failing that call in
 * one repository's folder makes only that repository's `POST .../pulls/refresh?repo_id=…` reject, which
 * fills `failedRepos`. The plain GET only reads stored links and never calls the forge, so the refresh
 * is the one route a repository can fail.
 *
 * The task's clause (2) says "primary rows unnamed"; merged #2055 names EVERY row of a multi-repository
 * list by its repository (`pullStore.ts` `normalizedRepos` keeps every name, `PullChip.tsx` `Row`
 * prefixes it), and PullChipMultiRepo.test.tsx expects "orbyn-engineering #12 Pull 12". This spec
 * follows the merged UI and the mock test. The unnamed primary row is the ordinary one-repository case,
 * asserted in the last test.
 *
 * Same-number fixtures: the stand-in keeps one pull fixture per number unless a fixture names `repoDir`, the folder
 * of the one checkout it belongs to; `gh pr view` then answers from the fixture of the folder it runs in. The first
 * four tests link the ONE #31 in both repositories. The last test links #41 in both, with a different title in each
 * (the second repository's fixture carries `repoDir: "second-repo"`), so the two rows differ by title and not only
 * by repository name. Those fixtures are `unlisted`: `gh pr list` omits them, so no branch can auto-link them.
 */

test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 900 };

const SHARED_PULL = 31;
const SHARED_TITLE = "Shared pull";
const PRIMARY_ONLY_PULL = 32;
const PRIMARY_ONLY_TITLE = "Primary-only pull";

/** Two different pull requests that share one number: the stand-in answers each repository's folder with its own. */
const SPLIT_PULL = 41;
const SPLIT_PRIMARY_TITLE = "Primary's forty-one";
const SPLIT_SECOND_TITLE = "Second's forty-one";

const fixtures: PullFixture[] = [
  { number: SPLIT_PULL, title: SPLIT_PRIMARY_TITLE, headRefName: "split-primary", baseRefName: "main", author: { login: "ada" }, unlisted: true },
  { number: SPLIT_PULL, title: SPLIT_SECOND_TITLE, headRefName: "split-second", baseRefName: "main", author: { login: "grace" }, repoDir: "second-repo", unlisted: true },
  {
    number: SHARED_PULL,
    title: SHARED_TITLE,
    headRefName: "shared-branch",
    baseRefName: "main",
    author: { login: "ada" },
  },
  {
    number: PRIMARY_ONLY_PULL,
    title: PRIMARY_ONLY_TITLE,
    headRefName: "primary-only-branch",
    baseRefName: "main",
    author: { login: "grace" },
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

/**
 * A fresh thread in the two repositories, with the shared #31 linked in both and #32 linked in the
 * primary only. Both links are written through the service's own scoped pull routes.
 */
async function startMultiThread(): Promise<{ id: string; primary: string; second: string }> {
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
  const primary = folder.repos.find((repo) => repo.repo_id === projectId);
  const second = folder.repos.find((repo) => repo.repo_id === secondRepoId);
  if (!primary || !second) throw new Error("The task folder is missing a repository.");

  await link(thread.id, undefined, SHARED_PULL);
  await link(thread.id, undefined, PRIMARY_ONLY_PULL);
  await link(thread.id, secondRepoId, SHARED_PULL);
  expect(await links(thread.id)).toEqual([SHARED_PULL, PRIMARY_ONLY_PULL]);
  expect(await links(thread.id, secondRepoId)).toEqual([SHARED_PULL]);
  return { id: thread.id, primary: primary.name, second: second.name };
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
const rowFor = (dialog: Locator, label: string) =>
  dialog.getByRole("button", { name: label, exact: true }).locator("..");

/** The pulls and watches routes of this thread, for the no-repo_id assertion of an ordinary thread. */
function isPullsOrWatches(pathname: string, threadId: string): boolean {
  const base = `/api/threads/${threadId}`;
  return pathname === `${base}/pulls` || pathname.startsWith(`${base}/pulls/`) || pathname === `${base}/watches`;
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ multiRepo: true, fakeEngines: true, forge: fixtures }));
  // The primary's bare remote is service.remote. The second repository gets one of its own, so the
  // service resolves a real GitHub-shaped origin in each checkout and neither is the other's.
  const run = dirname(service.dataDir);
  const secondRemote = join(run, "github.com/o/second.git");
  mkdirSync(dirname(secondRemote), { recursive: true });
  git(run, "init", "-q", "--bare", "-b", "main", secondRemote);
  const secondRepo = makeRepo(run, "second-repo", secondRemote);
  secondRepoId = (await trustRepository(secondRepo)).id;
});
test.afterAll(() => service.stop());

test("the header chip sums both repositories' links and keeps the shared number as a row per repository", async ({ page }) => {
  const thread = await startMultiThread();
  const chip = await openThread(page, thread.id);
  // Every repository's list arrives before the count: one repository alone would read #31.
  await expect(chip).toHaveText("PRs 3", { timeout: 30_000 });

  const dialog = await openChip(page, chip);
  await expect(dialog.getByText("3 linked pull requests", { exact: true })).toBeVisible();
  await expect(dialog.locator(".pr-open")).toHaveCount(3);

  const primaryShared = `${thread.primary} #${SHARED_PULL} ${SHARED_TITLE}`;
  const primaryOnly = `${thread.primary} #${PRIMARY_ONLY_PULL} ${PRIMARY_ONLY_TITLE}`;
  const secondShared = `${thread.second} #${SHARED_PULL} ${SHARED_TITLE}`;
  await expect(dialog.getByRole("button", { name: primaryShared, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: primaryOnly, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: secondShared, exact: true })).toBeVisible();

  // #31 exists in both repositories: two separate rows, not one row counted twice.
  await expect(dialog.getByRole("button", { name: new RegExp(`#${SHARED_PULL} ${SHARED_TITLE}$`) })).toHaveCount(2);

  // Merged #2055 names the primary row too (see the file comment); only an ordinary one-repository
  // thread has an unnamed row, which the last test asserts.
  await expect(dialog.getByRole("button", { name: `#${SHARED_PULL} ${SHARED_TITLE}`, exact: true })).toHaveCount(0);

  // The service kept two links in the primary and one in the second, so the count cannot come from
  // one repository's list being read twice.
  expect(await links(thread.id)).toEqual([SHARED_PULL, PRIMARY_ONLY_PULL]);
  expect(await links(thread.id, secondRepoId)).toEqual([SHARED_PULL]);
});

test("Watch on a non-primary row sends its repo_id, and the service keeps that repository's watch", async ({ page }) => {
  const thread = await startMultiThread();
  const chip = await openThread(page, thread.id);
  await expect(chip).toHaveText("PRs 3", { timeout: 30_000 });

  const dialog = await openChip(page, chip);
  const secondLabel = `${thread.second} #${SHARED_PULL} ${SHARED_TITLE}`;
  const primaryLabel = `${thread.primary} #${SHARED_PULL} ${SHARED_TITLE}`;
  const secondWatch = rowFor(dialog, secondLabel).getByRole("switch", { name: "Watch" });
  await expect(secondWatch).not.toBeChecked();
  await expect(rowFor(dialog, primaryLabel).getByRole("switch", { name: "Watch" })).not.toBeChecked();

  const sent = page.waitForRequest((request) => {
    return request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${thread.id}/pulls/${SHARED_PULL}/watch`;
  });
  await secondWatch.check();
  const request = await sent;
  expect(new URL(request.url()).searchParams.get("repo_id")).toBe(secondRepoId);

  // The switch writes the non-primary repository's scope, and the service keeps the watch under its
  // repo_id; the primary's list stays empty, even for the same #31.
  await expect.poll(async () => (await watchesOf(thread.id, secondRepoId)).map((row) => `${row.repo_id}:${row.number}`)).toEqual([
    `${secondRepoId}:${SHARED_PULL}`,
  ]);
  await expect.poll(async () => (await watchesOf(thread.id)).map((row) => row.number)).toEqual([]);

  // Reopening reads the watch back from the service, so the checked switch is the kept watch and not
  // only the optimistic state of the click.
  await chip.click();
  await expect(dialog).toHaveCount(0);
  const reopened = await openChip(page, chip);
  await expect(rowFor(reopened, secondLabel).getByRole("switch", { name: "Watch" })).toBeChecked();
  await expect(rowFor(reopened, primaryLabel).getByRole("switch", { name: "Watch" })).not.toBeChecked();
});

test("Unlink on a non-primary row removes only that repository's link", async ({ page }) => {
  const thread = await startMultiThread();
  const chip = await openThread(page, thread.id);
  await expect(chip).toHaveText("PRs 3", { timeout: 30_000 });

  const dialog = await openChip(page, chip);
  const secondRow = rowFor(dialog, `${thread.second} #${SHARED_PULL} ${SHARED_TITLE}`);
  const sent = page.waitForRequest((request) => {
    return request.method() === "DELETE" && new URL(request.url()).pathname === `/api/threads/${thread.id}/pulls/${SHARED_PULL}`;
  });
  await secondRow.getByRole("button", { name: `Unlink #${SHARED_PULL}` }).click();
  const request = await sent;
  expect(new URL(request.url()).searchParams.get("repo_id")).toBe(secondRepoId);

  // Read the links back from the service for BOTH repositories: only the second lost its #31.
  await expect.poll(async () => [await links(thread.id), await links(thread.id, secondRepoId)]).toEqual([
    [SHARED_PULL, PRIMARY_ONLY_PULL],
    [],
  ]);

  // The shared row of the second repository is gone; the primary's #31 and #32 stay, and the chip
  // drops from three links to two.
  await expect(dialog.getByRole("button", { name: `${thread.second} #${SHARED_PULL} ${SHARED_TITLE}`, exact: true })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: `${thread.primary} #${SHARED_PULL} ${SHARED_TITLE}`, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: `${thread.primary} #${PRIMARY_ONLY_PULL} ${PRIMARY_ONLY_TITLE}`, exact: true })).toBeVisible();
  await expect(chip).toHaveText("PRs 2");
});

test("one repository's failing read is named with its own Retry, and the other repository's list stays", async ({ page }) => {
  const thread = await startMultiThread();
  const chip = await openThread(page, thread.id);
  await expect(chip).toHaveText("PRs 3", { timeout: 30_000 });
  const dialog = await openChip(page, chip);
  const fails = dialog.locator(".pr-fails");
  await expect(fails).toHaveCount(0);

  // The stand-in `gh` fails `pr view` in the second repository's folder only, as real gh does (message on stderr, non-zero exit).
  const message = "gh: HTTP 502: Bad Gateway (https://api.github.com/graphql)";
  service.ghEdit(0, { viewErrors: [{ repoDir: "second-repo", message }] });
  const refreshes: string[] = [];
  const collect = (request: Request) => {
    const url = new URL(request.url());
    if (request.method() === "POST" && url.pathname === `/api/threads/${thread.id}/pulls/refresh`) refreshes.push(url.searchParams.get("repo_id") ?? "primary");
  };
  page.on("request", collect);
  try {
    await dialog.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect(fails.getByText(`Couldn’t read ${thread.second}’s pull requests.`, { exact: true })).toBeVisible({ timeout: 30_000 });
    // Only the second repository is named, and both repositories' refreshes were asked for.
    await expect(fails.locator(".pr-fail")).toHaveCount(1);
    expect([...refreshes].sort()).toEqual(["primary", secondRepoId].sort());
    // The primary's rows stay on screen beside the failure line.
    await expect(dialog.getByRole("button", { name: `${thread.primary} #${SHARED_PULL} ${SHARED_TITLE}`, exact: true })).toBeVisible();
    await expect(dialog.getByRole("button", { name: `${thread.primary} #${PRIMARY_ONLY_PULL} ${PRIMARY_ONLY_TITLE}`, exact: true })).toBeVisible();
    // The service itself refused that one repository and nothing else.
    const calls = service.ghCalls().filter((call) => call[0] === "pr" && call[1] === "view");
    expect(calls.length).toBeGreaterThanOrEqual(2);

    // Retry asks again for the failed repository only: no request for the primary, and the line goes once it answers.
    service.ghEdit(0, { viewErrors: [] });
    const reads: string[] = [];
    const watchReads = (request: Request) => {
      const url = new URL(request.url());
      const route = url.pathname.split("/").slice(-2).join("/");
      const isRead = request.method() === "GET" && (url.pathname === `/api/threads/${thread.id}/pulls` || url.pathname === `/api/threads/${thread.id}/watches`);
      const isRefresh = request.method() === "POST" && url.pathname === `/api/threads/${thread.id}/pulls/refresh`;
      if (isRead || isRefresh) reads.push(`${isRefresh ? route : url.pathname.split("/").pop()}:${url.searchParams.get("repo_id") ?? "primary"}`);
    };
    page.on("request", watchReads);
    try {
      await fails.getByRole("button", { name: "Retry", exact: true }).click();
      await expect(fails).toHaveCount(0, { timeout: 30_000 });
    } finally {
      page.off("request", watchReads);
    }
    expect(reads.length).toBeGreaterThan(0);
    // Retry is a stored-link read (fresh: false), so it sends no forge-backed refresh at all, and certainly none for the primary.
    expect(reads.filter((read) => read.startsWith("pulls/refresh:"))).toEqual([]);
    expect(reads.filter((read) => read.endsWith(":primary"))).toEqual([]);
    expect(reads.every((read) => read.endsWith(`:${secondRepoId}`))).toBe(true);
    await expect(dialog.getByRole("button", { name: `${thread.second} #${SHARED_PULL} ${SHARED_TITLE}`, exact: true })).toBeVisible();
  } finally {
    page.off("request", collect);
  }
});

test("an ordinary one-repository thread sends no repo_id to pulls or watches routes", async ({ page }) => {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "One repository",
  });
  await page.setViewportSize(WINDOW);

  const seen: string[] = [];
  const offenders: string[] = [];
  const collect = (request: Request) => {
    const url = new URL(request.url());
    if (!isPullsOrWatches(url.pathname, thread.id)) return;
    const body = request.postData();
    seen.push(`${request.method()} ${url.pathname}${url.search}`);
    if (url.searchParams.has("repo_id")) offenders.push(`${request.method()} ${url.pathname}${url.search} (query)`);
    if (body?.includes("repo_id")) offenders.push(`${request.method()} ${url.pathname} (body ${body})`);
  };
  page.on("request", collect);

  try {
    await page.goto(`${service.page}#/threads/${thread.id}`);
    const chip = page.locator(".pr-chip");
    await expect(chip).toHaveCount(0);

    // Link #31 through the thread details card's own form (a POST body), then read the chip.
    const detailsToggle = page.getByRole("button", { name: "Details", exact: true });
    await expect(detailsToggle).toBeVisible({ timeout: 30_000 });
    if ((await detailsToggle.getAttribute("aria-pressed")) !== "true") await detailsToggle.click();
    const details = page.getByRole("dialog", { name: "Thread details" });
    await expect(details.getByText("No pull request yet", { exact: true })).toBeVisible({ timeout: 30_000 });
    await details.getByRole("button", { name: "Link by number" }).click();
    const linkDialog = page.getByRole("dialog", { name: "Link by number" });
    await linkDialog.getByRole("textbox", { name: "Pull request number" }).fill(String(SHARED_PULL));
    const linked = page.waitForResponse((response) => {
      return response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${thread.id}/pulls`;
    });
    await linkDialog.getByRole("button", { name: "Link", exact: true }).click();
    await linked;
    await expect(chip).toHaveText(`#${SHARED_PULL}`, { timeout: 30_000 });

    // An ordinary thread's row is the unnamed one: just the number and the title, no repository name.
    if ((await detailsToggle.getAttribute("aria-pressed")) === "true") await detailsToggle.click();
    await expect(details).toHaveCount(0);
    await chip.click();
    const dialog = page.getByRole("dialog", { name: "Pull requests" });
    const pullRows = dialog.locator(".pr-open");
    await expect(pullRows).toHaveCount(1);
    await expect(pullRows).toHaveAttribute("aria-label", `#${SHARED_PULL} ${SHARED_TITLE}`);

    // Exercise a watch, a refresh and an unlink, so the request collector sees each kind of call.
    await dialog.getByRole("switch", { name: "Watch" }).check();
    await expect.poll(async () => (await watchesOf(thread.id)).map((row) => row.number)).toEqual([SHARED_PULL]);

    const refreshed = page.waitForResponse((response) => {
      return response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${thread.id}/pulls/refresh`;
    });
    await dialog.getByRole("button", { name: "Refresh", exact: true }).click();
    await refreshed;
    await expect(dialog.getByRole("button", { name: "Refresh", exact: true })).toBeEnabled();

    const deleted = page.waitForResponse((response) => {
      return response.request().method() === "DELETE" && new URL(response.url()).pathname === `/api/threads/${thread.id}/pulls/${SHARED_PULL}`;
    });
    await dialog.getByRole("button", { name: `Unlink #${SHARED_PULL}` }).click();
    await deleted;
    // Wait for the read after the unlink, so its GETs are recorded before the listener comes off.
    await expect(page.locator(".pr-chip")).toHaveCount(0);
  } finally {
    page.off("request", collect);
  }

  expect(seen).toEqual(
    expect.arrayContaining([
      `GET /api/threads/${thread.id}/pulls`,
      `GET /api/threads/${thread.id}/watches`,
      `POST /api/threads/${thread.id}/pulls`,
      `POST /api/threads/${thread.id}/pulls/${SHARED_PULL}/watch`,
      `POST /api/threads/${thread.id}/pulls/refresh`,
      `DELETE /api/threads/${thread.id}/pulls/${SHARED_PULL}`,
    ]),
  );
  expect(offenders).toEqual([]);
});

test("two different pull requests with one number in two repositories stay two rows with their own titles", async ({ page }) => {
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
  await link(thread.id, undefined, SPLIT_PULL);
  await link(thread.id, secondRepoId, SPLIT_PULL);

  const chip = await openThread(page, thread.id);
  await expect(chip).toHaveText("PRs 2", { timeout: 30_000 });
  const dialog = await openChip(page, chip);
  // Each repository's #41 is read from its own checkout, so the two rows differ in title, not only in repository name.
  await expect(dialog.getByRole("button", { name: `${primary} #${SPLIT_PULL} ${SPLIT_PRIMARY_TITLE}`, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: `${second} #${SPLIT_PULL} ${SPLIT_SECOND_TITLE}`, exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: `${primary} #${SPLIT_PULL} ${SPLIT_SECOND_TITLE}`, exact: true })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: `${second} #${SPLIT_PULL} ${SPLIT_PRIMARY_TITLE}`, exact: true })).toHaveCount(0);
});
