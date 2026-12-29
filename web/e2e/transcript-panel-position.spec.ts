import { expect, test, type Page } from "@playwright/test";

async function visitActivity(page: Page, phone: boolean) {
  const toggle = page.getByRole("button", { name: "Show side panel", exact: true });
  const panel = page.getByRole("complementary", { name: "Thread context" });
  await toggle.press("Enter");
  if (phone) await expect(page.locator(".transcript")).toBeHidden();
  const activity = panel.getByRole("tab", { name: "Activity" });
  if (!(await activity.isVisible())) {
    await panel.getByRole("button", { name: "Open a tab" }).press("Enter");
    await page.getByRole("menuitem", { name: /^Activity/ }).first().press("Enter");
  }
  await expect(activity).toHaveAttribute("aria-selected", "true");
  await (phone ? panel.getByRole("button", { name: "Close side panel" }) : toggle).press("Enter");
  await expect(panel).toBeHidden();
  await expect(toggle).toBeFocused();
}

for (const width of [320, 1440]) {
  test(`opening Activity keeps the reading position and follows a pinned reply at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 760 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.addInitScript(() =>
      localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ welcomeDone: true, foldersNotice: false, projectFolders: true })),
    );
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const log = page.locator(".transcript");
    const draft = page.locator(".composer textarea").first();
    const jump = page.getByRole("button", { name: "Jump to latest" });
    await expect(log.locator(".msg-assistant").first()).toBeVisible();
    await draft.fill("Keep the date range inclusive.");
    await page.evaluate(async () => { await document.fonts.ready; });
    // Stay outside the 80px follow zone, even at desktop width.
    await expect.poll(() => log.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeGreaterThan(205);
    await log.evaluate((el) => { el.scrollTop = 125; });
    await expect(jump).toBeVisible();
    await visitActivity(page, width === 320);
    await expect(jump).toBeVisible();
    await expect.poll(() => log.evaluate((el) => el.scrollTop)).toBe(125);
    await expect(draft).toHaveValue("Keep the date range inclusive.");

    await jump.click();
    await expect(jump).toBeHidden();
    await visitActivity(page, width === 320);
    await expect.poll(() => log.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThan(2);
    await expect(jump).toBeHidden();
  });
}

test("Tab keeps message controls visible while reading a narrow transcript", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const log = page.getByRole("log", { name: "Thread messages" });
  const copy = log.getByRole("button", { name: "Copy table" });
  await expect(copy).toBeAttached({ timeout: 20_000 });
  await page.evaluate(async () => { await document.fonts.ready; });
  await log.focus();
  // Tab from the log instead of focusing the target directly, which would scroll it into view.
  for (let step = 0; step < 12; step++) {
    await page.keyboard.press("Tab");
    if (await copy.evaluate((el) => el === document.activeElement)) break;
  }
  await expect(copy).toBeFocused();
  await expect(copy).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("Shift+Tab");
  await expect(log.locator(".md-table-wrap :focus")).toBeInViewport();
});
