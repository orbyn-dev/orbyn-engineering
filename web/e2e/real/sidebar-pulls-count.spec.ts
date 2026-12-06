import { expect, test, type Page } from "@playwright/test";
import { startProject, type PullFixture, type Service } from "./service";

/**
 * `sidebar-pulls-count` and `sidebar-pulls-count-zero` (issue 2749), in a real browser against a real `orbynd` and a stand-in
 * `gh`. The left bar's Pull requests row ends in a bare number: the open pull requests that wait on the person (a review
 * asked of them, or theirs and ready to merge), and nothing at zero. The stand-in's signed-in person is `me`.
 *
 * Open here: #1 asks `me` for a review, #2 is `me`'s own and approved with passing checks, #3 and #4 wait on someone else,
 * and #5 is a draft that asks `me` (a draft waits on its author). So two wait on the person.
 */

test.setTimeout(120_000);

const pass = [{ name: "build", status: "COMPLETED", conclusion: "SUCCESS" }];
const fixtures: PullFixture[] = [
  { number: 1, title: "Return to the page", headRefName: "feat-one", author: { login: "ada" }, reviewers: ["me"] },
  { number: 2, title: "Calendar feed token", headRefName: "feat-two", author: { login: "me" }, reviewDecision: "APPROVED", statusCheckRollup: pass },
  { number: 3, title: "Usage filters", headRefName: "feat-three", author: { login: "ada" }, reviewers: ["grace"] },
  { number: 4, title: "Settings rows", headRefName: "feat-four", author: { login: "me" }, statusCheckRollup: pass },
  { number: 5, title: "Draft icon picker", headRefName: "feat-five", author: { login: "ada" }, isDraft: true, reviewers: ["me"] },
];

let service: Service;
const row = (page: Page) => page.getByRole("link", { name: /^Pull requests/ });

test.beforeAll(async () => {
  ({ service } = await startProject({ fakeEngines: true, forge: fixtures }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 1000 }));

test("the row shows the number of open pull requests waiting on the person, and drops it when nothing waits", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await expect(page.locator(".pull-rows > li").first()).toBeVisible({ timeout: 30_000 });
  const count = row(page).locator(".nav-count");
  // A bare number in the muted ink at the end of the row.
  await expect(count).toHaveText("2", { timeout: 30_000 });
  await expect(row(page)).toHaveAccessibleName("Pull requests 2 pull requests wait for you");
  expect(await count.evaluate((node) => getComputedStyle(node).color)).toBe(await page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.color = "var(--color-muted)";
    document.body.append(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  }));

  // The review is no longer asked and the ready one is no longer approved: nothing waits, so the number leaves.
  // The service reuses a row's details until the forge says it was updated, so each edit moves its update time too.
  service.ghEdit(1, { reviewers: [], updatedAt: "2026-10-02T00:00:00Z" });
  service.ghEdit(2, { reviewDecision: "", updatedAt: "2026-10-02T00:00:00Z" });
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(count).toHaveCount(0, { timeout: 30_000 });
  await expect(row(page)).toHaveAccessibleName("Pull requests");

  // One asks again, and the number comes back as 1 (the singular).
  service.ghEdit(3, { reviewers: ["me"], updatedAt: "2026-10-03T00:00:00Z" });
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(count).toHaveText("1", { timeout: 30_000 });
  await expect(row(page)).toHaveAccessibleName("Pull requests 1 pull request waits for you");
});
