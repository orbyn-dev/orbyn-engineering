import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * Frame "Review and comments: narrow panel", measured in a real layout at 320 px (the jsdom ReviewPanel tests have no layout).
 * The comments are written the way a person writes them: line comments in Changes on the mock thread t-approval, whose diff has a
 * very long file name. Two are sent with Send all to engine, so they sit under Open; a third stays a draft. The window is made
 * narrow only after that, because the stores keep their state while the window resizes.
 */

const LONG = "crates/orbyn-core/tests/approval_expiry_with_a_long_test_file_name_to_check_row_wrapping.rs";

type Box = { x: number; y: number; width: number; height: number };

async function boxOf(locator: Locator): Promise<Box> {
  const box = await locator.boundingBox();
  expect(box, "the element has a box").not.toBeNull();
  return box!;
}

async function openTab(page: Page, name: RegExp) {
  const tab = page.getByRole("tab", { name });
  if (await tab.count()) {
    await tab.first().click();
    return;
  }
  await page.getByRole("button", { name: "Open a tab" }).click();
  await page.getByRole("menuitem", { name }).click();
}

async function comment(page: Page, line: number, text: string) {
  await page.getByRole("button", { name: `Comment on line ${line}`, exact: true }).click();
  await page.getByRole("textbox", { name: /^Review comment on/ }).fill(text);
  await page.getByRole("button", { name: "Comment", exact: true }).click();
  await expect(page.getByRole("note", { name: /^Review comment / }).filter({ hasText: text })).toBeVisible();
}

test("review-comments-narrow: at 320 px the actions wrap under the text, the path shortens from the left and Send all to engine has its own row", async ({ page }) => {
  test.setTimeout(90_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-approval");
  await page.getByRole("button", { name: "Show side panel" }).click();

  await openTab(page, /^Changes/);
  await comment(page, 84, "First sent comment");
  await comment(page, 86, "Second sent comment");
  await openTab(page, /^Review and comments/);
  await page.getByRole("button", { name: "Send all to engine" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Send 2 comments" }).click();
  await expect(page.locator('section[aria-label="Open"] .review-item')).toHaveCount(2);

  await openTab(page, /^Changes/);
  await page.locator(`[data-diff-row="${LONG}"]`).click();
  await comment(page, 1, "Does inside() reject //evil.com?");
  await openTab(page, /^Review and comments/);

  await page.setViewportSize({ width: 320, height: 640 });
  // The phone layout puts the panel away on the resize; let that settle before reaching it again.
  await page.waitForTimeout(800);
  // A phone-width window puts the panel away; the Details row for the changed files brings it back, then the tab is chosen again.
  if (!(await page.locator(".review-panel").isVisible())) {
    await page.getByRole("button", { name: "Details", exact: true }).click();
    await page.getByRole("dialog", { name: "Thread details" }).getByRole("button", { name: /Changes|file/ }).first().click();
    await openTab(page, /^Review and comments/);
  }
  const panel = page.locator(".review-panel");
  await expect(panel).toBeVisible();

  const drafts = panel.locator('section[aria-label="Drafts"]');
  const open = panel.locator('section[aria-label="Open"]');
  await expect(drafts.locator(".review-item")).toHaveCount(1);
  await expect(open.locator(".review-item")).toHaveCount(2);
  const draft = drafts.locator(".review-item");

  // (1) A path longer than its box is cut from the left: review.css sets direction rtl, hides the overflow and draws the ellipsis.
  const path = draft.locator(".review-path");
  await expect(path).toHaveAttribute("title", LONG);
  const style = await path.evaluate((element) => {
    const computed = getComputedStyle(element);
    return { direction: computed.direction, textOverflow: computed.textOverflow, overflow: computed.overflow, whiteSpace: computed.whiteSpace };
  });
  expect(style).toEqual({ direction: "rtl", textOverflow: "ellipsis", overflow: "hidden", whiteSpace: "nowrap" });
  expect(await path.evaluate((element) => element.scrollWidth > element.clientWidth), "the long path overflows its box").toBe(true);
  const pathBox = await boxOf(path);
  expect(pathBox.x + pathBox.width, "the path ends inside the window").toBeLessThanOrEqual(320 + 1);

  // (2) The actions sit in their own block under the text, and the page never scrolls sideways. Sent comments carry no actions.
  const text = await boxOf(draft.locator(".review-comment"));
  const actions = await boxOf(draft.locator(".review-actions"));
  expect(actions.y, "the actions block starts below the text block").toBeGreaterThanOrEqual(text.y + text.height - 1);
  for (const name of ["Edit comment", "Delete comment"]) {
    const button = await boxOf(draft.getByRole("button", { name, exact: true }));
    expect(button.y, `${name} is below the text`).toBeGreaterThanOrEqual(text.y + text.height - 1);
    expect(button.x + button.width, `${name} is inside the window`).toBeLessThanOrEqual(320 + 1);
  }
  await expect(open.getByRole("button", { name: /^(Edit|Delete) comment$/ })).toHaveCount(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true);
  expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);

  // (3) At 360 px and under, Send all to engine takes the whole row under the "Drafts · 1" heading.
  const heading = await boxOf(drafts.getByRole("heading", { name: "Drafts · 1" }));
  const send = drafts.getByRole("button", { name: "Send all to engine" });
  const sendBox = await boxOf(send);
  const overlapX = sendBox.x < heading.x + heading.width && heading.x < sendBox.x + sendBox.width;
  const overlapY = sendBox.y < heading.y + heading.height && heading.y < sendBox.y + sendBox.height;
  expect(overlapX && overlapY, "the button does not overlap the heading").toBe(false);
  expect(sendBox.y, "the button is on the row below the heading").toBeGreaterThanOrEqual(heading.y + heading.height - 1);
  expect(sendBox.x).toBeGreaterThanOrEqual(-1);
  expect(sendBox.x + sendBox.width).toBeLessThanOrEqual(320 + 1);
  expect(sendBox.y + sendBox.height).toBeLessThanOrEqual(640 + 1);
});
