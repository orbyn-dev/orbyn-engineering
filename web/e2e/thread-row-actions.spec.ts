import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * shell-thread-row-actions in a browser, on the mock: a sidebar thread row's Snooze and Settle strip is hidden at rest,
 * appears on pointer hover and on keyboard focus (and stays while focus is inside it), goes away when the pointer or focus
 * leaves, and on a narrow touch window a left swipe reveals it and a right swipe puts it away. Tab from a focused row reaches
 * Snooze then Settle, and Shift+Tab walks back, under both motion preferences. Visibility is read from the computed style,
 * which is what the fade and the Tab order follow. Not asserted: the fade's timing curve, the strip's gradient, or the
 * multi-selected row that always shows it.
 */
// Narrow windows open the thread list in a drawer.
async function open(page: Page, width: number, to = "/%23/threads/t-done", motion: "reduce" | "no-preference" = "reduce") {
  await page.setViewportSize({ width, height: 800 });
  await page.emulateMedia({ reducedMotion: motion });
  await page.goto(`/__mock/scenario/default?to=${to}`);
  if (width === 390) await page.getByRole("button", { name: "Show sidebar" }).click();
  const rows = page.locator(".thread-row");
  await expect(rows.nth(1)).toBeVisible();
  return rows;
}
const strip = (row: Locator) => row.locator(".row-actions");
const shown = async (row: Locator) => (await strip(row).evaluate((element) => {
  const style = getComputedStyle(element);
  return style.visibility === "visible" && style.opacity === "1";
}));

test("shell-thread-row-actions: Snooze and Settle appear on hover and on keyboard focus, and go away when the pointer or focus leaves", async ({ page }) => {
  const rows = await open(page, 1400);
  const row = rows.nth(1);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeHidden();
  expect(await shown(row)).toBe(false);

  await row.hover();
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeVisible();
  await expect(row.getByRole("button", { name: "Settle thread" })).toBeVisible();
  await expect.poll(() => shown(row)).toBe(true);
  await page.mouse.move(700, 790);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeHidden();

  // Keyboard: Tab into the tree until a thread row has focus. Its strip shows, and it goes away when focus leaves the row.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  const focused = page.locator("a.thread-row:focus");
  for (let presses = 0; presses < 60 && (await focused.count()) === 0; presses += 1) await page.keyboard.press("Tab");
  await expect(focused).toHaveCount(1);
  // Tag the row, so the locator keeps naming it after it loses :focus (a bare `:focus` locator would match nothing, and the hidden check would pass for the wrong reason).
  await focused.first().evaluate((element) => element.setAttribute("data-probe-row", ""));
  const active = page.locator("a.thread-row[data-probe-row]");
  await expect(active.getByRole("button", { name: "Snooze thread" })).toBeVisible();
  await expect(active.getByRole("button", { name: "Settle thread" })).toBeVisible();
  await active.evaluate((element) => (element as HTMLElement).blur());
  await expect(active).toHaveCount(1);
  await expect(active.getByRole("button", { name: "Snooze thread" })).toBeHidden();
  await expect(active.locator(".row-actions")).toBeHidden();
});

test("shell-thread-row-actions: on a narrow touch window a left swipe reveals the strip and a right swipe puts it away", async ({ page }) => {
  const rows = await open(page, 390, "/%23/");
  const row = rows.nth(1);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeHidden();
  const touch = (type: "pointerdown" | "pointermove" | "pointerup", x: number) => row.evaluate((element, args) => {
    const box = element.getBoundingClientRect();
    element.dispatchEvent(new PointerEvent(args.type, {
      bubbles: true, cancelable: true, pointerType: "touch", pointerId: 7, isPrimary: true,
      clientX: box.left + args.x, clientY: box.top + box.height / 2,
    }));
  }, { type, x });
  await touch("pointerdown", 200);
  await touch("pointermove", 120);
  await touch("pointerup", 120);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeVisible();
  await expect(row.getByRole("button", { name: "Settle thread" })).toBeVisible();
  await touch("pointerdown", 100);
  await touch("pointermove", 190);
  await touch("pointerup", 190);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeHidden();
});

// The hover card opens on focus after 150 ms. Tab from the focused row must still land on Snooze, then Settle, and Shift+Tab must
// walk back, with the strip staying visible the whole way, under either motion preference.
for (const motion of ["no-preference", "reduce"] as const) {
  test(`shell-thread-row-actions: Tab from a focused row reaches Snooze then Settle and Shift+Tab walks back, with ${motion === "reduce" ? "reduced" : "full"} motion`, async ({ page }) => {
    const rows = await open(page, 1400, "/%23/threads/t-done", motion);
    await expect(rows.nth(1)).toBeVisible();
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    const focused = page.locator("a.thread-row:focus");
    for (let presses = 0; presses < 60 && (await focused.count()) === 0; presses += 1) await page.keyboard.press("Tab");
    await expect(focused).toHaveCount(1);
    await focused.first().evaluate((element) => element.setAttribute("data-probe-row", ""));
    const row = page.locator("a.thread-row[data-probe-row]");
    const snooze = row.getByRole("button", { name: "Snooze thread" });
    const settle = row.getByRole("button", { name: "Settle thread" });
    await expect(snooze).toBeVisible();
    // Past the hover card's delay, so the card is open when Tab is pressed.
    await page.waitForTimeout(400);
    await page.keyboard.press("Tab");
    await expect(snooze).toBeFocused();
    await expect(settle).toBeVisible();
    await page.keyboard.press("Tab");
    await expect(settle).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(snooze).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(row).toBeFocused();
  });
}
