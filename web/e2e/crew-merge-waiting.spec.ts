import { expect, test } from "@playwright/test";

/**
 * KC3 (needs-one-source-inbox, row 3) in a browser against the mock's `crew-merge-waiting` scenario: the Inbox's Merges row for a
 * merge that landed and waits for the person's review is named by the Review queue read, says what waits and has one button that
 * opens Activity filtered to Reviewer. The jsdom twin is `needsyou/mergeWait.test.tsx`. Not asserted: the other Inbox rows, Comment,
 * Revert and Looks good (not connected), or the real service's own read (the Linux box starts no Crew worker).
 */
test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto("/__mock/scenario/crew-merge-waiting");
  await page.goto("/#/crew/inbox");
});

test("KC3: the Inbox's merge that waits for review is one Merges row and Open in Activity opens filtered Activity", async ({ page }) => {
  const list = page.getByRole("list", { name: "Needs you" });
  const row = list.getByRole("listitem").and(page.locator("[data-kind='merge']"));
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Follow the next parameter after sign-in");
  await expect(row).toContainText("claude · Sonnet 5.5 · Medium risk");
  await expect(row).toContainText("The merge waits for you");
  await expect(row.getByRole("button")).toHaveText(["Open in Activity"]);
  const bar = page.getByRole("group", { name: "Filter the inbox" });
  await expect(bar.getByRole("button", { name: "Merges 1" })).toBeVisible();
  await expect(bar.getByRole("button", { name: "Needs you 1" })).toBeVisible();

  const writes: string[] = [];
  page.on("request", (request) => { if (request.method() !== "GET") writes.push(`${request.method()} ${new URL(request.url()).pathname}`); });
  await row.getByRole("button", { name: /Open in Activity/ }).click();
  await expect(page).toHaveURL(/#\/crew\/activity\?filter=reviewer/);
  expect(writes).toEqual([]);
});
