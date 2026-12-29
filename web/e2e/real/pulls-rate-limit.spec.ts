import { expect, test as base, type Page } from "@playwright/test";
import type { PullFixture, Service } from "./service";
import { startReviewProject } from "./workspace/reviewFixtures";

// The service caches a spent GitHub limit for two minutes even after the fake
// forge resets. Isolate each case so neither starts with the other's pause.
const test = base.extend<{ service: Service }>({
  service: async ({ page }, runTest) => {
    await page.setViewportSize({ width: 1500, height: 1000 });
    const { service } = await startReviewProject(fixtures);
    try {
      await runTest(service);
    } finally {
      await service.stop();
    }
  },
});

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

const detail = (page: Page, title: string) => page.getByRole("article", { name: title });

test("a spent rate limit pauses the details filters: every row, a neutral banner, a paused chip", async ({ page, service }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "More review options" }).click();
  await page.getByRole("menuitem", { name: "Table view" }).click();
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

test("a viewed mark GitHub does not save is kept here and the toast says so", async ({ page, service }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "Merged", exact: true }).click();
  await page.getByRole("option", { name: /Marked later/ }).click();
  const article = detail(page, "Marked later");
  await expect(article).toBeVisible();
  await article.getByRole("tab", { name: /^Files changed/ }).click();
  const files = article.getByRole("tabpanel", { name: /^Files changed/ });
  const count = files.getByRole("status").filter({ has: page.getByRole("progressbar", { name: "Review progress" }) });
  await expect(count).toHaveText("0 of 2 files viewed");
  await expect(article.getByText(/GitHub is limiting requests/)).toHaveCount(0);
  // GitHub's GraphQL limit is spent, as it is for a busy account, so the mark mutation cannot
  // run. The person's mark is kept by this service, and the toast says GitHub did not save it.
  service.ghEdit(0, { rateLimited: true });
  try {
    await files.getByRole("checkbox", { name: "Viewed src/g.ts" }).click();
    await expect(page.getByText(/GitHub did not save the viewed mark for src\/g\.ts\. It is kept in Orbyn\./)).toBeVisible();
    await expect(count).toHaveText("1 of 2 files viewed");
    await expect(files.getByRole("checkbox", { name: "Viewed src/g.ts" })).toBeChecked();
  } finally {
    service.ghEdit(0, { rateLimited: false });
  }
});
