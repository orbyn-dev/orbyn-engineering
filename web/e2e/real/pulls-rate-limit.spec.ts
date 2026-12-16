import { expect, test, type Page } from "@playwright/test";
import { startProject, type PullFixture, type Service } from "./service";

/**
 * A spent GitHub limit makes the service pause its details reads for two minutes (forge/cache.rs). That pause is the
 * service's, so it outlives the test that caused it: these two tests run in a service of their own, so nothing in
 * pulls.spec.ts reads a paused page (the "Request changes" test failed there when it followed the viewed-mark test). Inside this file
 * the filter test goes first: it needs the reviewer details unpaused, which the viewed-mark test's spent limit takes away for two minutes.
 */

const PATCH = "@@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more";
const fixtures: PullFixture[] = [
  { number: 1, title: "First layer", createdAt: "2026-08-01T00:00:00Z", headRefName: "feat-one", baseRefName: "main", author: { login: "ada" } },
  { number: 3, title: "Unrelated fix", createdAt: "2026-08-03T00:00:00Z", headRefName: "fix-three", author: { login: "ada" }, reviewers: ["me"] },
  {
    number: 6,
    title: "Marked later",
    createdAt: "2026-08-06T00:00:00Z",
    headRefName: "feat-six",
    state: "MERGED",
    author: { login: "ada" },
    files: [
      { filename: "src/g.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH },
      { filename: "src/h.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+h" },
    ],
  },
];

let service: Service;
const detail = (page: Page, title: string) => page.getByRole("article", { name: title });

test.beforeAll(async () => {
  ({ service } = await startProject({ fakeEngines: true, forge: fixtures }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 1000 }));

test("a spent rate limit pauses the details filters: every row, a neutral banner, a paused chip", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "More review options" }).click();
  await page.getByRole("menuitem", { name: "Table view" }).click();
  // Earlier tests left some pull requests closed, so only that there are rows is asserted.
  await expect(page.locator(".pull-rows > li").first()).toBeVisible();
  // The reviewer filter is offered once reviews are known.
  await page.getByRole("button", { name: /^Filters/ }).click();
  await page.getByRole("dialog", { name: "Filters" }).getByRole("checkbox", { name: "Needs my review" }).click();
  await page.keyboard.press("Escape");
  // The forge's limit is spent before the person refreshes, which asks for every row's details afresh.
  service.ghEdit(0, { rateLimited: true });
  try {
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect(page.getByText(/GitHub is limiting requests, so the reviewer and check filters are paused\. They resume (at \d\d:\d\d|soon)\./)).toBeVisible();
    await expect(page.getByRole("button", { name: "Retry", exact: true })).toHaveCount(0);
    await expect(page.locator(".pull-rows > li").first()).toBeVisible();
    await expect(page.locator(".pulls-chipwrap-tip .pull-tip")).toHaveText("Paused");
  } finally {
    service.ghEdit(0, { rateLimited: false });
  }
});

test("a viewed mark GitHub does not save is kept here and the toast says so", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "Merged", exact: true }).click();
  await page.getByRole("option", { name: /Marked later/ }).click();
  const article = detail(page, "Marked later");
  await expect(article).toBeVisible();
  await article.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(article.getByRole("status")).toHaveText("0 of 2 files viewed");
  // GitHub's GraphQL limit is spent, as it is for a busy account, so the mark mutation cannot
  // run. The person's mark is kept by this service, and the toast says GitHub did not save it.
  service.ghEdit(0, { rateLimited: true });
  try {
    await article.getByRole("checkbox", { name: "Viewed src/g.ts" }).click();
    await expect(page.getByText(/It is kept in Orbyn/)).toBeVisible();
    await expect(article.getByRole("status")).toHaveText("1 of 2 files viewed");
    await expect(article.getByRole("checkbox", { name: "Viewed src/g.ts" })).toBeChecked();
  } finally {
    service.ghEdit(0, { rateLimited: false });
  }
});
