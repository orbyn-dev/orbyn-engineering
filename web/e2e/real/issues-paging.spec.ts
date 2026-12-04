import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startGitLabStandIn, type GitLabIssueFixture, type GitLabStandIn, type RecordedGitLabRequest } from "./gitlab-standin";

/**
 * Frame evidence for the Issues page's paging and tracker menu, in a browser against a real `orbynd` with `ORBYN_ISSUES=1` and the
 * GitLab stand-in (`gitlab-standin.ts`), seeded with 130 open issues. No browser route is mocked. Each test reaches one Designer state
 * and writes a screenshot named by the frame id to `$ORBYN_FRAME_EVIDENCE_DIR` (default `test-results/frame-evidence`).
 *
 * Frames: t3gap-issues-paging-more, -loading, -error, -last, -phone and t3gap-issues-list-tracker-menu (kit/t3gap_frames_d.py,
 * t3gap_frames_a.py). The frames say a tracker lists 100 issues a page. The page asks the service with no `limit`, the service's
 * default is 50, so the first page is `per_page` rows (read from the request the stand-in recorded, never assumed) and the 130 issues
 * are three pages. Every number below is derived from that recorded `per_page`.
 *
 * A failing next page: the service turns a failed scope into a 200 `IssueList` with the tracker in `failed` and no cursor
 * (`issues/mod.rs`). Since #2300 the page keeps its rows, draws the failure strip in the service's words with a Retry, keeps
 * Load more, and Load more asks again with the cursor it had. The error and phone tests run that against the real service.
 */

test.setTimeout(120_000);

const HOST = "https://gitlab.example.test";
const SCOPE = "acme/widgets";
const TOTAL = 130;
const WINDOW = { width: 1500, height: 1000 };
const PHONE = { width: 390, height: 844 };

const issue = (iid: number): GitLabIssueFixture => ({
  iid,
  title: `Paging issue ${iid}`,
  description: `Body ${iid}.`,
  state: "opened",
  labels: [],
  assignees: [],
  author: "grace",
});

interface Booted {
  gitlab: GitLabStandIn;
  service: Service;
  stop(): Promise<void>;
}

async function boot(issues: GitLabIssueFixture[], extra: { forge?: boolean } = {}): Promise<Booted> {
  const gitlab = await startGitLabStandIn({ scope: SCOPE, issues });
  const { service } = await startProject({
    issues: true,
    ...(extra.forge ? { forge: true } : {}),
    env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  });
  // The project's origin names the GitLab host and the scope (the stand-in gh project already has an origin, so it is moved; GitHub keeps its stored scope).
  try {
    execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`], { stdio: "ignore" });
  } catch {
    execFileSync("git", ["-C", service.repo, "remote", "set-url", "origin", `${HOST}/${SCOPE}.git`]);
  }
  const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/gitlab/connect", { host: HOST, token: gitlab.token, scope: SCOPE });
  expect(row).toMatchObject({ tracker: "gitlab", connected: true });
  return {
    gitlab,
    service,
    stop: async () => {
      await service.stop();
      await gitlab.stop();
    },
  };
}

const rows = (page: Page) => page.locator(".iss-rows > li");
const loadMore = (page: Page) => page.getByRole("button", { name: "Load more", exact: true });

/** The stand-in's recorded list reads (`GET /issues`), oldest first. */
const listReads = (gitlab: GitLabStandIn): RecordedGitLabRequest[] => gitlab.requests.filter((request) => request.method === "GET" && request.path === `${gitlab.prefix}/issues`);
const readsOfPage = (gitlab: GitLabStandIn, number: number) => listReads(gitlab).filter((request) => request.query.page === String(number)).length;

/** Opens the list and returns the page size the service asked GitLab for, read from the first recorded list request. */
async function openList(page: Page, gitlab: GitLabStandIn, service: Service): Promise<number> {
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(rows(page).first()).toBeVisible({ timeout: 30_000 });
  const perPage = Number(listReads(gitlab)[0]?.query.per_page);
  expect(perPage).toBeGreaterThan(0);
  expect(perPage).toBeLessThan(TOTAL);
  await expect(rows(page)).toHaveCount(perPage);
  return perPage;
}

async function evidence(page: Page, id: string): Promise<void> {
  const dir = process.env.ORBYN_FRAME_EVIDENCE_DIR ?? "test-results/frame-evidence";
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${id}.png`), fullPage: true });
}

const top = async (locator: Locator): Promise<number> => {
  const box = await locator.boundingBox();
  expect(box).not.toBeNull();
  return box?.y ?? 0;
};

async function noHorizontalOverflow(page: Page): Promise<void> {
  const widths = await page.locator("html").evaluate((element) => ({ scroll: element.scrollWidth, client: element.clientWidth }));
  expect(widths.scroll).toBeLessThanOrEqual(widths.client);
}

test.describe("paging, one service for each test", () => {
  let booted: Booted;

  test.beforeEach(async ({ page }) => {
    await page.setViewportSize(WINDOW);
    booted = await boot(Array.from({ length: TOTAL }, (_, index) => issue(index + 1)));
  });
  test.afterEach(() => booted?.stop());

  test("more: Load more follows the last row, and the next page lands under the rows with no jump", async ({ page }) => {
    const { gitlab, service } = booted;
    const perPage = await openList(page, gitlab, service);
    // Observed: ONE Load more row after the last issue, a plain button; the first row is the newest issue. Differs from the frame in
    // size only: the frame's first page is 100 rows, the build's is `perPage` (the service default).
    await expect(loadMore(page)).toHaveCount(1);
    await expect(rows(page).first()).toContainText("Paging issue 130");
    expect(readsOfPage(gitlab, 1)).toBe(1);
    expect(readsOfPage(gitlab, 2)).toBe(0);
    await evidence(page, "t3gap-issues-paging-more");

    await loadMore(page).scrollIntoViewIfNeeded();
    const firstBefore = await top(rows(page).first());
    const firstText = await rows(page).first().innerText();
    const added = Math.min(perPage, TOTAL - perPage);
    await loadMore(page).click();
    await expect(rows(page)).toHaveCount(perPage + added);
    // Appended under the existing rows: the first row is the same row, at the same place, and exactly one request asked for page 2.
    expect(await rows(page).first().innerText()).toBe(firstText);
    expect(await top(rows(page).first())).toBe(firstBefore);
    await expect(rows(page).nth(perPage)).toContainText(`Paging issue ${TOTAL - perPage}`);
    expect(readsOfPage(gitlab, 2)).toBe(1);
    expect(readsOfPage(gitlab, 3)).toBe(0);
    // Forward only: no previous-page control and no page number.
    await expect(page.getByRole("button", { name: /previous|page \d/i })).toHaveCount(0);
  });

  test("loading: while the next page is read the button is busy and a second press sends nothing", async ({ page }) => {
    const { gitlab, service } = booted;
    const perPage = await openList(page, gitlab, service);
    const release = gitlab.holdListPage(2);
    try {
      await loadMore(page).click();
      await expect(loadMore(page)).toHaveAttribute("aria-busy", "true");
      await expect.poll(() => readsOfPage(gitlab, 2)).toBe(1);
      // Observed: the button stays enabled (aria-busy, with a spinner), the rows stay where they are, and a press does nothing.
      await expect(loadMore(page).locator(".iss-spin")).toBeVisible();
      await loadMore(page).click();
      await page.waitForTimeout(800);
      expect(readsOfPage(gitlab, 2)).toBe(1);
      await expect(rows(page)).toHaveCount(perPage);
      await evidence(page, "t3gap-issues-paging-loading");
    } finally {
      release();
    }
    await expect(rows(page)).toHaveCount(perPage + Math.min(perPage, TOTAL - perPage));
    await expect(loadMore(page)).not.toHaveAttribute("aria-busy", "true");
    expect(readsOfPage(gitlab, 2)).toBe(1);
  });

  test("error: a failing next page keeps the rows, says what failed, and Load more retries with the same cursor", async ({ page }) => {
    const { gitlab, service } = booted;
    const perPage = await openList(page, gitlab, service);
    gitlab.failListPage(2, 500);
    const next = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues" && response.url().includes("cursors="));
    await loadMore(page).click();
    const answer = await next;
    // The service's own answer for the failed page: 200, no rows, the tracker named in `failed`, no cursor left.
    expect(answer.status()).toBe(200);
    const body = (await answer.json()) as { issues: unknown[]; failed: { tracker: string; message: string }[]; next_cursors: Record<string, string> };
    expect(body.issues).toHaveLength(0);
    expect(body.failed.map((one) => one.tracker)).toEqual(["gitlab"]);
    expect(body.next_cursors).toEqual({});
    expect(gitlab.requests.filter((request) => request.query.page === "2").map((request) => request.status)).toEqual([500]);
    // Intended behaviour (#2300): the rows stay, a failure line names the tracker in the service's words, Load more stays as the retry.
    await expect(rows(page)).toHaveCount(perPage);
    const strip = page.getByRole("alert").filter({ hasText: "can’t be reached" });
    await expect(strip).toContainText(body.failed[0]!.message);
    await expect(loadMore(page)).toBeVisible();
    await evidence(page, "t3gap-issues-paging-error");
    // Load more asks page 2 again with the same cursor and, once the tracker answers, the next page lands under the rows.
    const cursor = listReads(gitlab).filter((request) => request.query.page === "2")[0]?.query;
    gitlab.failListPage(null);
    await loadMore(page).click();
    await expect(rows(page)).toHaveCount(perPage * 2);
    const retried = listReads(gitlab).filter((request) => request.query.page === "2");
    expect(retried.map((request) => request.status)).toEqual([500, 200]);
    expect(retried[1]?.query).toEqual(cursor);
    await expect(strip).toHaveCount(0);
    await evidence(page, "t3gap-issues-paging-error-retried");
  });

  test("last: once every page is read there is no Load more row and no empty row", async ({ page }) => {
    const { gitlab, service } = booted;
    const perPage = await openList(page, gitlab, service);
    let have = perPage;
    while ((await loadMore(page).count()) > 0) {
      const before = have;
      await loadMore(page).scrollIntoViewIfNeeded();
      await loadMore(page).click();
      await expect(rows(page)).not.toHaveCount(before);
      have = await rows(page).count();
    }
    expect(have).toBe(TOTAL);
    await expect(rows(page)).toHaveCount(TOTAL);
    await expect(page.locator(".iss-more")).toHaveCount(0);
    // No empty row, and no request past the last page the service advertised.
    for (const text of await rows(page).allInnerTexts()) expect(text.trim()).not.toBe("");
    const pages = Math.ceil(TOTAL / perPage);
    expect(readsOfPage(gitlab, pages)).toBe(1);
    expect(readsOfPage(gitlab, pages + 1)).toBe(0);
    await expect(rows(page).last()).toContainText("Paging issue 1");
    await evidence(page, "t3gap-issues-paging-last");
  });

  test("phone: at 390 px the merged list ends in Load more, and a failed page keeps the rows", async ({ page }) => {
    const { gitlab, service } = booted;
    await page.setViewportSize(PHONE);
    const perPage = await openList(page, gitlab, service);
    await expect(loadMore(page)).toBeVisible();
    await noHorizontalOverflow(page);
    await evidence(page, "t3gap-issues-paging-phone");
    gitlab.failListPage(2, 500);
    await loadMore(page).scrollIntoViewIfNeeded();
    await loadMore(page).click();
    await expect.poll(() => gitlab.requests.filter((request) => request.query.page === "2").map((request) => request.status)).toEqual([500]);
    // Intended behaviour (#2300): same as the desktop error state: rows stay, a failure line, Load more kept.
    await expect(rows(page)).toHaveCount(perPage);
    await expect(page.getByRole("alert").filter({ hasText: "can’t be reached" })).toBeVisible();
    await expect(loadMore(page)).toBeVisible();
    await noHorizontalOverflow(page);
    await evidence(page, "t3gap-issues-paging-phone-error");
  });
});

test.describe("tracker menu with two trackers", () => {
  let booted: Booted;

  test.beforeAll(async () => {
    booted = await boot([1, 2, 3].map((iid) => ({ ...issue(iid), title: `GitLab menu issue ${iid}` })), { forge: true });
    await booted.service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  });
  test.afterAll(() => booted?.stop());
  test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

  test("the menu lists both trackers, and picking one narrows the list to its rows and shows it chosen", async ({ page }) => {
    await page.goto(`${booted.service.page}#/issues`);
    await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
    const gitlabRows = rows(page).filter({ hasText: "· GitLab" });
    const githubRows = rows(page).filter({ hasText: "· GitHub" });
    await expect(gitlabRows).toHaveCount(3, { timeout: 30_000 });
    await expect(githubRows.first()).toBeVisible();
    const githubCount = await githubRows.count();
    await expect(rows(page)).toHaveCount(3 + githubCount);

    await page.getByRole("button", { name: "Tracker: All trackers" }).click();
    const menu = page.getByRole("group", { name: "Tracker" });
    await expect(menu).toBeVisible();
    // Observed: the menu lists All trackers and one row per tracker the build knows (the frame lists the five trackers with an
    // Unavailable word for a failed one); the connected ones say Connected after their scope.
    await expect(menu.getByRole("button", { name: /^All trackers/ })).toHaveAttribute("aria-pressed", "true");
    await expect(menu.getByRole("button", { name: /^GitHub/ })).toContainText("o/r · Connected");
    await expect(menu.getByRole("button", { name: /^GitLab/ })).toContainText(`${SCOPE} · Connected`);
    await expect(menu.getByRole("button", { name: /^GitLab/ })).toHaveAttribute("aria-pressed", "false");
    await evidence(page, "t3gap-issues-list-tracker-menu");

    await menu.getByRole("button", { name: /^GitLab/ }).click();
    await expect(page.getByRole("button", { name: "Tracker: GitLab" })).toBeVisible();
    await expect(rows(page)).toHaveCount(3);
    await expect(githubRows).toHaveCount(0);
    for (const text of await rows(page).allInnerTexts()) expect(text).toContain("GitLab menu issue");
    // The menu closes on a pick; reopen it only once it is gone, so the click does not land on a closing menu. The leaving menu is
    // aria-hidden and inert at once but stays mounted for its exit, and the trigger still toggles it shut until it unmounts, so
    // wait for the element itself (includeHidden), not for the accessible group, which vanishes the moment the exit starts.
    await expect(page.getByRole("group", { name: "Tracker", includeHidden: true })).toHaveCount(0);
    await page.getByRole("button", { name: "Tracker: GitLab" }).click();
    await expect(page.getByRole("group", { name: "Tracker" }).getByRole("button", { name: /^GitLab/ })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("group", { name: "Tracker" }).getByRole("button", { name: /^GitHub/ })).toHaveAttribute("aria-pressed", "false");
  });
});
