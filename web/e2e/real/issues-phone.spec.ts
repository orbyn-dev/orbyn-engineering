import { expect, test, type Locator, type Page } from "@playwright/test";
import { resolve } from "node:path";
import { readForgeState } from "./forge-state";
import { startProject, type Service } from "./service";

/**
 * The phone layout at 390 px of two designed frames, against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh` (no
 * real GitHub: the connection names the `o/r` scope), measured in the page and never by screenshot:
 *
 * - t3gap-issue-detail-phone: the issue page is one column. The `@media (max-width: 760px)` rule of `issues.css` gives `.iss-cols`
 *   a single grid track, so the side column sits under the main one at the same x, and nothing scrolls sideways.
 * - t3gap-issue-linked-phone: the Linked pull requests card (in the main column) and the Linked threads card (in the side column)
 *   are stacked, each one inside the viewport, with the long title and the thread buttons kept inside their card.
 *
 * The stand-in serves the template files and the linked pull requests of issue #7; the thread link is a real
 * `POST /api/threads/:id/issue-links`. A linked pull request's checks come from a `gh pr view` the stand-in does not answer for
 * these numbers, so the checks are unknown and draw nothing (the card is measured without them).
 *
 * Not covered: the New issue dialog at 390 px. The phone page bar offers no New issue button (IssuesPage draws it only on wider
 * layouts), so there is no way to open the dialog there.
 */

test.setTimeout(90_000);

const PHONE = { width: 390, height: 844 };

const LONG_PR = "Retry the queue after the worker restarts and keep every job that was running when the process was stopped";
const LONG_THREAD = "Investigate why the retry queue loses a running job when the worker is restarted twice in a row";
const LONG_TEMPLATE = "Report a reproducible crash that happens only while the worker is restarting under load";
const LONG_ABOUT = "Use this form when the service stops, restarts or loses work and you can describe the steps that lead to it";

let service: Service;
let projectId = "";
let threadId = "";

const statePath = () => resolve(service.binDir, "..", "gh-state.json");

/** The element's rectangle in the page. */
const rect = (locator: Locator) =>
  locator.evaluate((element) => {
    const box = element.getBoundingClientRect();
    return { x: box.x, y: box.y, right: box.right, bottom: box.bottom, width: box.width, height: box.height };
  });

/** The element has no horizontal overflow: what it holds fits its own width. */
async function noHorizontalOverflow(page: Page, selector: string) {
  const widths = await page.locator(selector).first().evaluate((element) => ({ scroll: element.scrollWidth, client: element.clientWidth }));
  expect(widths.scroll, `${selector} scrolls sideways`).toBeLessThanOrEqual(widths.client);
}

/** The one-line cut of a text: it does not wrap, hides what does not fit and ends with an ellipsis; and it really was cut. */
async function cutWithEllipsis(locator: Locator) {
  const style = await locator.evaluate((element) => {
    const computed = getComputedStyle(element);
    return { overflow: computed.overflowX, ellipsis: computed.textOverflow, white: computed.whiteSpace, scroll: element.scrollWidth, client: element.clientWidth };
  });
  expect(style.overflow).toBe("hidden");
  expect(style.ellipsis).toBe("ellipsis");
  expect(style.white).toBe("nowrap");
  // The text is longer than its box, so the ellipsis is really drawn.
  expect(style.scroll).toBeGreaterThan(style.client);
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: true, issues: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  // Issue #7 reports two pull requests, the first with a long title, and the repository holds one long template file.
  const state = readForgeState(statePath());
  const issues = (state.issues as { number: number }[]).map((issue) =>
    issue.number === 7
      ? {
          ...issue,
          closedByPullRequestsReferences: [
            { number: 31, title: LONG_PR, url: "https://github.com/o/r/pull/31", state: "OPEN", isDraft: false, repository: { nameWithOwner: "o/r" } },
            { number: 32, title: "Add a retry limit", url: "https://github.com/o/r/pull/32", state: "OPEN", isDraft: false, repository: { nameWithOwner: "o/r" } },
          ],
        }
      : issue,
  );
  service.ghEdit(0, {
    issues,
    templates: [{ name: "crash.md", content: `---\nname: ${LONG_TEMPLATE}\nabout: ${LONG_ABOUT}\n---\n\n**What happened?**\n` }],
  });
  // A thread with a long title is linked to the issue, so the Linked threads card has a row to measure.
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: LONG_THREAD });
  threadId = thread.id;
  await service.api("POST", `/api/threads/${threadId}/issue-links`, { tracker: "github", scope: "o/r", key: "7" });
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await page.setViewportSize(PHONE);
});

async function openIssue(page: Page) {
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".iss-body").first()).toContainText("The queue stalls when the worker restarts.");
  expect(await page.evaluate(() => window.innerWidth)).toBe(PHONE.width);
}

test("the issue page is one column at 390 px and does not scroll sideways", async ({ page }) => {
  await openIssue(page);
  // The phone layout draws no back link of its own: the page bar has the arrow.
  await expect(page.locator("a.iss-back")).toHaveCount(0);
  // One grid track: a computed `grid-template-columns` of one length, not a length and a 280 px column.
  const tracks = await page.locator(".iss-cols").evaluate((element) => getComputedStyle(element).gridTemplateColumns.trim().split(/\s+/));
  expect(tracks).toHaveLength(1);
  expect(await page.locator(".iss-detail").evaluate((element) => getComputedStyle(element).paddingLeft)).toBe("16px");

  const cols = await rect(page.locator(".iss-cols"));
  const left = await rect(page.locator(".iss-left"));
  const right = await rect(page.locator(".iss-right"));
  // Both columns span the whole row at the same x, and the side column starts below the end of the main one.
  expect(left.x).toBeCloseTo(cols.x, 0);
  expect(right.x).toBeCloseTo(left.x, 0);
  expect(left.width).toBeCloseTo(cols.width, 0);
  expect(right.width).toBeCloseTo(cols.width, 0);
  expect(right.y).toBeGreaterThanOrEqual(left.bottom - 1);
  expect(cols.right).toBeLessThanOrEqual(PHONE.width);
  await expect(page.getByRole("group", { name: "Facts" })).toBeVisible();

  await noHorizontalOverflow(page, "html");
  await noHorizontalOverflow(page, ".main");
  await noHorizontalOverflow(page, ".iss-detail");
});

test("the linked pull requests and linked threads cards are stacked and stay inside the screen", async ({ page }) => {
  await openIssue(page);
  const pulls = page.getByRole("group", { name: "Linked pull requests" });
  const threads = page.getByRole("group", { name: "Linked threads" });
  await expect(pulls).toBeVisible();
  await expect(pulls.getByRole("heading", { name: "Linked pull requests · 2" })).toBeVisible();
  await expect(pulls.locator(".iss-prs > li")).toHaveCount(2);
  await expect(threads).toBeVisible();
  await expect(threads.locator(`a[href="#/threads/${threadId}"]`)).toBeVisible();
  await expect(threads.getByRole("button", { name: "Start a thread from this issue" })).toBeVisible();
  await expect(threads.getByRole("button", { name: "Link to a thread…" })).toBeVisible();

  const prs = await rect(pulls);
  const thr = await rect(threads);
  // Stacked: the pull request card ends before the thread card starts, and the two overlap in no row.
  expect(prs.bottom).toBeLessThanOrEqual(thr.y + 1);
  // Each is one full-width card inside the 16 px gutters, never wider than the screen.
  for (const card of [prs, thr]) {
    expect(card.x).toBeGreaterThanOrEqual(0);
    expect(card.right).toBeLessThanOrEqual(PHONE.width);
    expect(card.width).toBeGreaterThan(PHONE.width / 2);
  }
  expect(thr.x).toBeCloseTo(prs.x, 0);
  expect(thr.width).toBeCloseTo(prs.width, 0);

  // The long pull request title wraps inside its card (it has no ellipsis rule), so the card does not outgrow its box.
  const title = pulls.locator(".iss-pr-line b").first();
  await expect(title).toHaveText(LONG_PR);
  const titleBox = await rect(title);
  expect(titleBox.right).toBeLessThanOrEqual(prs.right);
  expect(titleBox.height).toBeGreaterThan(await title.evaluate((element) => parseFloat(getComputedStyle(element).lineHeight) || 0));
  // The number comes first in the second line, in the same card.
  await expect(pulls.locator(".iss-pr-sub").first()).toContainText("#31");

  // The thread row and its two buttons stay inside the thread card, whether they wrap or not.
  for (const button of [threads.getByRole("button", { name: "Start a thread from this issue" }), threads.getByRole("button", { name: "Link to a thread…" })]) {
    const box = await rect(button);
    expect(box.x).toBeGreaterThanOrEqual(thr.x);
    expect(box.right).toBeLessThanOrEqual(thr.right);
  }
  const row = await rect(threads.locator(".iss-threads a").first());
  expect(row.right).toBeLessThanOrEqual(thr.right);

  await noHorizontalOverflow(page, "html");
  await noHorizontalOverflow(page, ".main");
  await noHorizontalOverflow(page, ".iss-detail");
});
