import { expect, test, type Page, type Response } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { send, settled, startProject, threadIdOf, type PullFixture, type Service } from "./service";

/**
 * F70 (#2859 & #2860): second-repository pull request details, review guide, and "Work on this"
 * against a real `orbynd` (`ORBYN_MULTI_REPO=1`), real browser, and the stand-in `gh`.
 *
 * Both the project's primary repository and a second trusted repository hold pull request #12,
 * with identical `updatedAt` timestamps so only repository-scoped caching keeps their batched
 * `/api/pulls/details` entries separate. No route, response, or page state is mocked.
 */

test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 900 };
const SAME = 12;
const PRIMARY_TITLE = "Primary's twelve";
const SECOND_TITLE = "Second's twelve";
const PRIMARY_BRANCH = "feat-primary";
const SECOND_BRANCH = "feat-second";
const PRIMARY_SHA = "1111111111111111111111111111111111111111";
const SECOND_SHA = "2222222222222222222222222222222222222222";
const GUIDE_STOP_TITLE = "Second's stop";
const GUIDE_STOP_SUMMARY = "Walk through the second repo change.";
const GUIDE_STOP_FILE = "second.txt";
const GUIDE_STOP_NOTE = "Added in second repo";
const GUIDE_STOP_QUESTION = "Should we validate input?";

const fixtures: PullFixture[] = [
  {
    number: SAME,
    title: PRIMARY_TITLE,
    body: "Primary repository pull body.",
    headRefName: PRIMARY_BRANCH,
    baseRefName: "main",
    author: { login: "ada" },
    createdAt: "2026-09-01T00:00:00Z",
    updatedAt: "2026-10-01T00:00:00Z",
    headRefOid: PRIMARY_SHA,
    reviewers: [],
    issueComments: [
      { id: 101, body: "Primary note", user: { login: "ada" }, created_at: "2026-10-01T00:00:00Z" },
    ],
    files: [
      {
        filename: "primary.txt",
        status: "added",
        additions: 1,
        deletions: 0,
        patch: "@@ -0,0 +1 @@\n+primary",
      },
    ],
  },
  {
    number: SAME,
    title: SECOND_TITLE,
    body: "Second repository pull body.",
    headRefName: SECOND_BRANCH,
    baseRefName: "main",
    author: { login: "grace" },
    createdAt: "2027-01-02T03:04:05Z",
    // Keep the exact same updatedAt as primary #12 so cache isolation depends on repo scoping.
    updatedAt: "2026-10-01T00:00:00Z",
    headRefOid: SECOND_SHA,
    reviewers: ["me"],
    issueComments: [
      { id: 201, body: "Second note one", user: { login: "grace" }, created_at: "2026-10-01T00:00:00Z" },
      { id: 202, body: "Second note two", user: { login: "ada" }, created_at: "2026-10-01T01:00:00Z" },
      { id: 203, body: "Second note three", user: { login: "grace" }, created_at: "2026-10-01T02:00:00Z" },
    ],
    files: [
      {
        filename: GUIDE_STOP_FILE,
        status: "added",
        additions: 2,
        deletions: 0,
        patch: "@@ -0,0 +1,2 @@\n+second\n+change",
      },
    ],
    repoDir: "second-repo",
    unlisted: true,
  },
];

interface RepoRow {
  id: string;
  name: string;
  path: string;
  trusted: boolean;
}

interface PullLink {
  number: number;
  title: string;
}

interface PullDetailsRequestBody {
  pulls?: { project_id: string; repo_id?: string; number: number; updated_at?: string | null }[];
}

interface PullDetailsRow {
  project_id: string;
  repo_id?: string;
  number: number;
  created_at?: string;
  comment_count?: number;
  requested_reviewers?: { name: string; kind: string }[];
}

interface PullDetailsResponseBody {
  details: PullDetailsRow[];
}

let service: Service;
let projectId = "";
let secondRepoId = "";

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

/** A real Git repository on main with its own bare origin and the PR head branch pushed for checkout. */
function makeSecondRepo(parent: string, name: string, remote: string): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  git(path, "init", "-q", "-b", "main");
  git(path, "add", ".");
  git(path, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First");
  git(path, "remote", "add", "origin", remote);
  git(path, "push", "-q", "origin", "main");

  git(path, "checkout", "-q", "-b", SECOND_BRANCH);
  writeFileSync(join(path, GUIDE_STOP_FILE), "second\nchange\n");
  git(path, "add", ".");
  git(path, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "Second feature");
  git(path, "push", "-q", "origin", SECOND_BRANCH);
  git(path, "checkout", "-q", "main");
  git(path, "branch", "-D", SECOND_BRANCH);
  return path;
}

/** Registers and trusts one repository of the project through the real routes. */
async function trustRepository(path: string): Promise<RepoRow> {
  const view = await service.api<{ repositories: RepoRow[] }>("GET", `/api/projects/${projectId}/repos`);
  const found = view.repositories.find((row) => row.path === path);
  const repository = found ?? (await service.api<RepoRow>("POST", `/api/projects/${projectId}/repos/add-folder`, { path }));
  if (!repository.trusted) {
    await service.api("POST", `/api/projects/${projectId}/repos/${encodeURIComponent(repository.id)}/trust`);
  }
  return repository;
}

function detailsResponseFor(
  page: Page,
  predicate: (body: PullDetailsRequestBody) => boolean,
): Promise<Response> {
  return page.waitForResponse((response) => {
    if (response.request().method() !== "POST") return false;
    if (new URL(response.url()).pathname !== "/api/pulls/details") return false;
    const body = response.request().postDataJSON() as PullDetailsRequestBody | null;
    return body !== null && predicate(body);
  });
}

test.beforeAll(async () => {
  // PullGuide chooses the first installed engine, and only the fake codex driver executes `[mcp-call:...]` turns.
  ({ service, projectId } = await startProject({
    multiRepo: true,
    fakeEngines: true,
    forge: fixtures,
    env: { ORBYN_CLAUDE_BIN: join(tmpdir(), "orbyn-e2e-missing-claude") },
  }));
  const run = dirname(service.dataDir);
  const secondRemote = join(run, "github.com/o/second.git");
  mkdirSync(dirname(secondRemote), { recursive: true });
  git(run, "init", "-q", "--bare", "-b", "main", secondRemote);
  secondRepoId = (await trustRepository(makeSecondRepo(run, "second-repo", secondRemote))).id;
});

test.afterAll(() => service.stop());

test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
});

test("batched /api/pulls/details carries repo_id for the second repository and prevents cross-repo cache collisions", async ({ page }) => {
  // 1. Open the pull requests list: populates the primary repository's #12 details cache.
  const listDetailsPromise = detailsResponseFor(
    page,
    (body) => Boolean(body.pulls?.some((row) => row.project_id === projectId && row.number === SAME && row.repo_id === undefined)),
  );
  await page.goto(`${service.page}#/pulls`);
  const listDetailsRes = await listDetailsPromise;
  expect(listDetailsRes.status()).toBe(200);
  const listDetailsBody = (await listDetailsRes.json()) as PullDetailsResponseBody;
  expect(listDetailsBody.details).toEqual([
    expect.objectContaining({
      project_id: projectId,
      number: SAME,
      created_at: "2026-09-01T00:00:00Z",
      comment_count: 1,
      requested_reviewers: [],
    }),
  ]);
  expect(listDetailsBody.details[0]?.repo_id).toBeUndefined();

  const primaryRow = page.getByRole("button", { name: new RegExp(PRIMARY_TITLE) });
  await expect(primaryRow).toBeVisible({ timeout: 15_000 });
  await primaryRow.click();
  await expect(page).toHaveURL(new RegExp(`#/pulls/${projectId}/${SAME}$`));

  const primaryArticle = page.getByRole("article", { name: PRIMARY_TITLE });
  await expect(primaryArticle).toBeVisible({ timeout: 15_000 });
  await expect(primaryArticle.getByText(`${PRIMARY_BRANCH} → main`)).toBeVisible();
  await expect(primaryArticle.getByRole("tab", { name: "Conversation · 1" })).toBeVisible({ timeout: 15_000 });
  await expect(primaryArticle.getByText("Your review is requested")).toHaveCount(0);

  // 2. Open the second repository's #12: must send repo_id and bypass the primary's cached entry.
  const secondDetailsPromise = detailsResponseFor(
    page,
    (body) => Boolean(body.pulls?.some((row) => row.project_id === projectId && row.number === SAME && row.repo_id === secondRepoId)),
  );
  await page.goto(`${service.page}#/pulls/${projectId}/${SAME}?repo=${encodeURIComponent(secondRepoId)}`);
  const secondDetailsRes = await secondDetailsPromise;
  expect(secondDetailsRes.status()).toBe(200);
  const secondDetailsReq = secondDetailsRes.request().postDataJSON() as PullDetailsRequestBody;
  expect(secondDetailsReq.pulls).toEqual([
    expect.objectContaining({ project_id: projectId, repo_id: secondRepoId, number: SAME }),
  ]);
  const secondDetailsBody = (await secondDetailsRes.json()) as PullDetailsResponseBody;
  expect(secondDetailsBody.details).toEqual([
    expect.objectContaining({
      project_id: projectId,
      repo_id: secondRepoId,
      number: SAME,
      created_at: "2027-01-02T03:04:05Z",
      comment_count: 3,
      requested_reviewers: [{ name: "me", kind: "user" }],
    }),
  ]);

  const secondArticle = page.getByRole("article", { name: SECOND_TITLE });
  await expect(secondArticle).toBeVisible({ timeout: 15_000 });
  await expect(secondArticle.getByText(`${SECOND_BRANCH} → main`)).toBeVisible();
  await expect(secondArticle.getByRole("tab", { name: "Conversation · 3" })).toBeVisible({ timeout: 15_000 });
  await expect(secondArticle.getByText("Your review is requested")).toBeVisible({ timeout: 15_000 });

  // 3. Re-opening the primary's #12 still shows the primary's own details, unaffected by the second repo read.
  const primaryAgainPromise = detailsResponseFor(
    page,
    (body) => Boolean(body.pulls?.some((row) => row.project_id === projectId && row.number === SAME && row.repo_id === undefined)),
  );
  await page.goto(`${service.page}#/pulls/${projectId}/${SAME}`);
  const primaryAgainBody = (await (await primaryAgainPromise).json()) as PullDetailsResponseBody;
  expect(primaryAgainBody.details).toEqual([
    expect.objectContaining({
      project_id: projectId,
      number: SAME,
      created_at: "2026-09-01T00:00:00Z",
      comment_count: 1,
      requested_reviewers: [],
    }),
  ]);
  expect(primaryAgainBody.details[0]?.repo_id).toBeUndefined();
  await expect(primaryArticle).toBeVisible({ timeout: 15_000 });
  await expect(primaryArticle.getByRole("tab", { name: "Conversation · 1" })).toBeVisible({ timeout: 15_000 });
  await expect(primaryArticle.getByText("Your review is requested")).toHaveCount(0);
});

test("second repository PR generates and renders its own review guide without mixing with primary", async ({ page }) => {
  await service.api("PUT", `/api/projects/${projectId}/preferences`, {
    values: { review_guides_enabled: true },
  });

  await Promise.all([
    page.waitForResponse((response) => new URL(response.url()).pathname === "/api/engines" && response.ok()),
    page.goto(`${service.page}#/pulls/${projectId}/${SAME}?repo=${encodeURIComponent(secondRepoId)}`),
  ]);

  const secondArticle = page.getByRole("article", { name: SECOND_TITLE });
  await expect(secondArticle).toBeVisible({ timeout: 15_000 });

  const guideRead = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return (
      response.request().method() === "GET" &&
      url.pathname === `/api/projects/${projectId}/pulls/${SAME}/guide` &&
      url.searchParams.get("repo_id") === secondRepoId
    );
  });
  await secondArticle.getByRole("tab", { name: /^Guide/ }).click();
  expect((await guideRead).status()).toBe(200);
  await expect(secondArticle.getByText("No review guide yet")).toBeVisible();

  const writeGuide = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return (
      response.request().method() === "POST" &&
      url.pathname === `/api/projects/${projectId}/pulls/${SAME}/guide` &&
      url.searchParams.get("repo_id") === secondRepoId
    );
  });
  await secondArticle.getByRole("button", { name: "Write a guide", exact: true }).click();
  const writeRes = await writeGuide;
  expect(writeRes.status()).toBe(201);
  const created = (await writeRes.json()) as { id: string };
  await expect(page).toHaveURL(new RegExp(`#/threads/${created.id}$`));
  await settled(service, created.id);

  const secondLinks = await service.api<PullLink[]>(
    "GET",
    `/api/threads/${created.id}/pulls?repo_id=${encodeURIComponent(secondRepoId)}`,
  );
  expect(secondLinks.map((pull) => ({ number: pull.number, title: pull.title }))).toEqual([
    { number: SAME, title: SECOND_TITLE },
  ]);
  const primaryLinks = await service.api<PullLink[]>("GET", `/api/threads/${created.id}/pulls`);
  expect(primaryLinks).toEqual([]);

  await service.api("PATCH", `/api/threads/${created.id}`, { permission_mode: "full_access" });
  const guideArgs = JSON.stringify({
    number: SAME,
    head_sha: SECOND_SHA.slice(0, 7),
    stops: [
      {
        title: GUIDE_STOP_TITLE,
        summary: GUIDE_STOP_SUMMARY,
        files: [{ path: GUIDE_STOP_FILE, note: GUIDE_STOP_NOTE }],
        questions: [GUIDE_STOP_QUESTION],
      },
    ],
  });
  await send(page, `[mcp-call:orbyn_pull_guide_write]${guideArgs}[/mcp-call]`, {
    id: created.id,
    title: `Review guide for #${SAME}`,
  });
  await settled(service, created.id);

  await page.goto(`${service.page}#/pulls/${projectId}/${SAME}?repo=${encodeURIComponent(secondRepoId)}`);
  const secondWithGuide = page.getByRole("article", { name: SECOND_TITLE });
  await expect(secondWithGuide).toBeVisible({ timeout: 15_000 });
  await secondWithGuide.getByRole("tab", { name: /^Guide/ }).click();
  const guideSection = secondWithGuide.getByRole("region", { name: "Review guide" });
  await expect(guideSection).toBeVisible({ timeout: 15_000 });
  await expect(guideSection.getByRole("heading", { level: 3, name: GUIDE_STOP_TITLE })).toBeVisible();
  await expect(guideSection.getByText(GUIDE_STOP_SUMMARY)).toBeVisible();
  await expect(guideSection.getByText(GUIDE_STOP_FILE)).toBeVisible();
  await expect(guideSection.getByText(GUIDE_STOP_NOTE)).toBeVisible();
  await expect(guideSection.getByText(GUIDE_STOP_QUESTION)).toBeVisible();

  const askGuide = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return (
      response.request().method() === "POST" &&
      url.pathname === `/api/projects/${projectId}/pulls/${SAME}/guide/ask` &&
      url.searchParams.get("repo_id") === secondRepoId
    );
  });
  await guideSection.getByRole("button", { name: `Ask about ${GUIDE_STOP_TITLE}`, exact: true }).click();
  const askRes = await askGuide;
  expect(askRes.status()).toBe(201);
  const asked = (await askRes.json()) as { thread: { id: string }; draft: string };
  expect(asked.draft).toContain(GUIDE_STOP_TITLE);
  await expect(page).toHaveURL(new RegExp(`#/threads/${asked.thread.id}$`));
  await expect(page.getByRole("textbox", { name: /^Message/ })).toHaveValue(new RegExp(GUIDE_STOP_TITLE));

  // Primary repository's #12 still has no guide.
  await page.goto(`${service.page}#/pulls/${projectId}/${SAME}`);
  const primaryArticle = page.getByRole("article", { name: PRIMARY_TITLE });
  await expect(primaryArticle).toBeVisible({ timeout: 15_000 });
  await primaryArticle.getByRole("tab", { name: /^Guide/ }).click();
  await expect(primaryArticle.getByText("No review guide yet")).toBeVisible();
  await expect(primaryArticle.getByText(GUIDE_STOP_TITLE)).toHaveCount(0);
  const primaryGuideState = await service.api<{ enabled: boolean; guide: unknown }>(
    "GET",
    `/api/projects/${projectId}/pulls/${SAME}/guide`,
  );
  expect(primaryGuideState).toEqual({ enabled: true, guide: null });
});

test("Work on this on the second repository PR creates a worktree thread linked to that repository", async ({ page }) => {
  await Promise.all([
    page.waitForResponse((response) => new URL(response.url()).pathname === "/api/engines" && response.ok()),
    page.goto(`${service.page}#/pulls/${projectId}/${SAME}?repo=${encodeURIComponent(secondRepoId)}`),
  ]);

  const secondArticle = page.getByRole("article", { name: SECOND_TITLE });
  await expect(secondArticle).toBeVisible({ timeout: 15_000 });

  const workReq = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return (
      response.request().method() === "POST" &&
      url.pathname === `/api/projects/${projectId}/pulls/${SAME}/work` &&
      url.searchParams.get("repo_id") === secondRepoId
    );
  });
  await secondArticle.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Work on this", exact: true }).click();
  const workRes = await workReq;
  expect(workRes.status()).toBe(201);
  const worked = (await workRes.json()) as { id: string };
  await expect(page).toHaveURL(new RegExp(`#/threads/${worked.id}$`));
  expect(threadIdOf(page)).toBe(worked.id);
  await expect(page.getByRole("heading", { name: SECOND_TITLE, exact: true })).toBeVisible({ timeout: 15_000 });

  const thread = await service.api<{
    id: string;
    title: string;
    cwd: string;
    worktree: { path: string; branch: string; base: string } | null;
  }>("GET", `/api/threads/${worked.id}`);
  expect(thread.title).toBe(SECOND_TITLE);
  expect(thread.cwd).toContain("second-repo");
  expect(thread.worktree?.branch).toBe(SECOND_BRANCH);

  const secondThreadPulls = await service.api<PullLink[]>(
    "GET",
    `/api/threads/${worked.id}/pulls?repo_id=${encodeURIComponent(secondRepoId)}`,
  );
  expect(secondThreadPulls.map((pull) => ({ number: pull.number, title: pull.title }))).toEqual([
    { number: SAME, title: SECOND_TITLE },
  ]);
  const primaryThreadPulls = await service.api<PullLink[]>("GET", `/api/threads/${worked.id}/pulls`);
  expect(primaryThreadPulls).toEqual([]);

  const secondLinked = await service.api<{ id: string }[]>(
    "GET",
    `/api/projects/${projectId}/pulls/${SAME}/linked-threads?repo_id=${encodeURIComponent(secondRepoId)}`,
  );
  expect(secondLinked.map((entry) => entry.id)).toContain(worked.id);
  const primaryLinked = await service.api<{ id: string }[]>(
    "GET",
    `/api/projects/${projectId}/pulls/${SAME}/linked-threads`,
  );
  expect(primaryLinked).toEqual([]);

  await page.goto(`${service.page}#/pulls/${projectId}/${SAME}?repo=${encodeURIComponent(secondRepoId)}`);
  const secondPage = page.getByRole("article", { name: SECOND_TITLE });
  await expect(secondPage).toBeVisible({ timeout: 15_000 });
  const secondLinkedCard = secondPage.locator(".pull-linked");
  await expect(secondLinkedCard).toContainText(SECOND_TITLE);
  await expect(secondLinkedCard).toContainText(SECOND_BRANCH);
  await secondLinkedCard.getByRole("link", { name: new RegExp(SECOND_TITLE) }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${worked.id}$`));

  await page.goto(`${service.page}#/pulls/${projectId}/${SAME}`);
  const primaryPage = page.getByRole("article", { name: PRIMARY_TITLE });
  await expect(primaryPage).toBeVisible({ timeout: 15_000 });
  await expect(primaryPage.locator(".pull-linked")).toContainText("No thread is linked to this pull request.");
});
