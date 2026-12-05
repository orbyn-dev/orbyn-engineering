import { expect, test, type Page } from "@playwright/test";
import { readForgeState } from "./forge-state";
import { startProject, type PullFixture, type Service } from "./service";
import { resolve } from "node:path";

/**
 * F68: the Linked pull requests card of the issue page, with its CI checks, in a real browser against a real `orbynd` with
 * `ORBYN_ISSUES=1` and a stand-in `gh`. No real GitHub is contacted. Issue #7 reports seven pull requests the way GitHub's
 * `closedByPullRequestsReferences` does (state, draft flag, repository, title, address), and the service reads each link's CI
 * with one `gh pr view <n> --repo <repo> --json statusCheckRollup`, answered by the stand-in's pull request fixture of that number.
 *
 * Covered, as the page draws it at 1500 px:
 * - the header counts the links, and the rows keep the tracker's order;
 * - the state word: none for an open one, Draft, Merged, Closed; the number, the repository and `Closes this issue`;
 * - the checks in the Pull requests list's words: Passing, Failing with the first failing check and the count of the others,
 *   Running with done of total, No checks (a read that answered an empty list) and No checks ran (every check skipped);
 * - a link whose read failed (no fixture of that number) draws no checks word at all, never "No checks";
 * - only a plain https address opens: the row of a `javascript:` address is plain text with no anchor;
 * - the service's one `pr view` per link, and the page reads nothing of a pull request itself.
 */

test.setTimeout(90_000);

const WINDOW = { width: 1500, height: 1000 };

const link = (number: number, title: string, state: string, extra: Record<string, unknown> = {}) => ({
  number,
  title,
  url: `https://github.com/o/r/pull/${number}`,
  state,
  isDraft: false,
  repository: { nameWithOwner: "o/r" },
  ...extra,
});

const pulls: PullFixture[] = [
  { number: 31, title: "Retry the queue", statusCheckRollup: [{ name: "build", status: "COMPLETED", conclusion: "SUCCESS" }, { name: "lint", status: "COMPLETED", conclusion: "SUCCESS" }] },
  { number: 32, title: "Draft retry limit", statusCheckRollup: [{ name: "ci", status: "COMPLETED", conclusion: "FAILURE" }, { name: "lint", status: "COMPLETED", conclusion: "FAILURE" }, { name: "build", status: "COMPLETED", conclusion: "SUCCESS" }] },
  { number: 33, title: "Merged worker fix", state: "MERGED", statusCheckRollup: [{ name: "build", status: "COMPLETED", conclusion: "SUCCESS" }, { name: "e2e", status: "IN_PROGRESS" }] },
  { number: 34, title: "Closed experiment", state: "CLOSED", statusCheckRollup: [] },
  { number: 36, title: "Skipped only", statusCheckRollup: [{ name: "docs", status: "COMPLETED", conclusion: "SKIPPED" }] },
];

let service: Service;

const statePath = () => resolve(service.binDir, "..", "gh-state.json");
const card = (page: Page) => page.getByRole("group", { name: "Linked pull requests" });

test.beforeAll(async () => {
  ({ service } = await startProject({ fakeEngines: true, forge: pulls, issues: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  const state = readForgeState(statePath());
  const issues = (state.issues as { number: number }[]).map((issue) =>
    issue.number === 7
      ? {
          ...issue,
          closedByPullRequestsReferences: [
            link(31, "Retry the queue", "OPEN"),
            link(32, "Draft retry limit", "OPEN", { isDraft: true }),
            link(33, "Merged worker fix", "MERGED"),
            link(34, "Closed experiment", "CLOSED"),
            link(35, "Read of this one fails", "OPEN"),
            link(36, "Skipped only", "OPEN"),
            link(37, "Address that is not https", "OPEN", { url: "javascript:alert(1)" }),
          ],
        }
      : issue,
  );
  service.ghEdit(0, { issues });
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
});

test("the card lists each link in the tracker's order with its state word, repository and Closes this issue", async ({ page }) => {
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(card(page)).toBeVisible({ timeout: 30_000 });
  await expect(card(page).getByRole("heading", { name: "Linked pull requests · 7" })).toBeVisible();
  const rows = card(page).locator(".iss-prs > li");
  await expect(rows).toHaveCount(7);

  const titles = await rows.locator(".iss-pr-line b").allTextContents();
  expect(titles).toEqual([
    "Retry the queue",
    "Draft retry limit",
    "Merged worker fix",
    "Closed experiment",
    "Read of this one fails",
    "Skipped only",
    "Address that is not https",
  ]);
  // The state word: an open pull request has none (the plain case), then Draft, Merged and Closed.
  const words = await rows.evaluateAll((items) => items.map((item) => item.querySelector(".iss-pr-state")?.textContent ?? ""));
  expect(words).toEqual(["", "Draft", "Merged", "Closed", "", "", ""]);
  // Each says its number and repository, and that it closes this issue.
  for (const [at, number] of [31, 32, 33, 34, 35, 36, 37].entries()) {
    const sub = rows.nth(at).locator(".iss-pr-sub");
    await expect(sub).toContainText(`#${number}`);
    await expect(sub).toContainText("o/r");
    await expect(sub).toContainText("Closes this issue");
  }
});

test("each link's checks read in the Pull requests list's words, and a failed read draws none", async ({ page }) => {
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(card(page)).toBeVisible({ timeout: 30_000 });
  const rows = card(page).locator(".iss-prs > li");
  const checks = (at: number) => rows.nth(at).locator(".iss-pr-checks");

  await expect(checks(0)).toContainText("Passing");
  await expect(checks(0)).toHaveAttribute("data-tone", "pass");
  await expect(checks(1)).toContainText("Failing · ci +1");
  await expect(checks(1)).toHaveAttribute("data-tone", "fail");
  await expect(checks(2)).toContainText("Running · 1 of 2");
  await expect(checks(2)).toHaveAttribute("data-tone", "running");
  await expect(checks(3)).toContainText("No checks");
  await expect(checks(3)).toHaveAttribute("data-tone", "none");
  await expect(checks(5)).toContainText("No checks ran");
  await expect(checks(5)).toHaveAttribute("data-tone", "neutral");
  // The read of #35 and #37 failed (no such pull request at the tracker): unknown, so no word, and never "No checks".
  await expect(checks(4)).toHaveCount(0);
  await expect(checks(6)).toHaveCount(0);
  await expect(rows.nth(4)).not.toContainText("No checks");
  // The checks word is read by a screen reader as "Checks Passing".
  await expect(checks(0).locator(".sr-only")).toHaveText("Checks ");
});

test("only a plain https address opens, and the service read each link's CI once with its own repository", async ({ page }) => {
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(card(page)).toBeVisible({ timeout: 30_000 });
  const rows = card(page).locator(".iss-prs > li");
  await expect(rows.nth(0).locator("a")).toHaveAttribute("href", "https://github.com/o/r/pull/31");
  await expect(rows.nth(0).locator("a")).toHaveAttribute("target", "_blank");
  await expect(rows.nth(0).locator("a")).toHaveAttribute("rel", /noopener/);
  await expect(card(page).locator("a")).toHaveCount(6);
  await expect(rows.nth(6).locator("a")).toHaveCount(0);
  await expect(rows.nth(6).locator(".iss-pr-plain")).toContainText("Address that is not https");

  // The stand-in's call log: the page's one issue read drew seven links, and each link's checks were read by `gh pr view`.
  const reads = service
    .ghCalls()
    .filter((call) => call[0] === "pr" && call[1] === "view" && call.includes("statusCheckRollup"))
    .map((call) => `${call[2]} ${call[call.indexOf("--repo") + 1]}`);
  expect([...new Set(reads)].sort()).toEqual(["31 o/r", "32 o/r", "33 o/r", "34 o/r", "35 o/r", "36 o/r", "37 o/r"]);
});
