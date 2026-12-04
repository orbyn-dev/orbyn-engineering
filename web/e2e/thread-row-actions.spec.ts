import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * shell-thread-row-actions in a browser, on the mock: a sidebar thread row's Snooze and Settle strip is hidden at rest,
 * appears on pointer hover and on keyboard focus (and stays while focus is inside it), goes away when the pointer or focus
 * leaves, and on a narrow touch window a left swipe reveals it and a right swipe puts it away. Visibility is read from the
 * computed style, which is what the fade and the Tab order follow. Not asserted: the fade's timing curve, the strip's
 * gradient, or the multi-selected row that always shows it.
 */
async function open(page: Page, width: number) {
  await page.setViewportSize({ width, height: 800 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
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
  const other = rows.nth(2);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeHidden();
  expect(await shown(row)).toBe(false);

  await row.hover();
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeVisible();
  await expect(row.getByRole("button", { name: "Settle thread" })).toBeVisible();
  expect(await shown(row)).toBe(true);
  await page.mouse.move(700, 790);
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeHidden();

  // Keyboard: focusing the row shows its strip, Tab into the strip keeps it, and Tab past it puts it away.
  await page.keyboard.press("Shift");
  await row.evaluate((element) => (element as HTMLElement).focus());
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(row.getByRole("button", { name: "Snooze thread" })).toBeFocused();
  await expect(row.getByRole("button", { name: "Settle thread" })).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(row.getByRole("button", { name: "Settle thread" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(row.getByRole("button", { name: "Settle thread" })).toBeHidden();
  await expect(other).toBeVisible();
});

test("shell-thread-row-actions: on a narrow touch window a left swipe reveals the strip and a right swipe puts it away", async ({ page }) => {
  const rows = await open(page, 390);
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
