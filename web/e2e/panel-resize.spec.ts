import { expect, test, type Locator, type Page } from "@playwright/test";
import { tabMenuAction } from "./support/workspacePanel";

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  // The side panel no longer opens by itself: it is one remembered open or closed state. These tests start open.
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true })));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await expect(page.locator(".transcript-inner")).toBeVisible();
  await expect(page.locator(".composer-box")).toBeVisible();
});

/** The panel slides in; the handle is where it will stay only once its box stops moving. */
async function settledBox(handle: Locator) {
  let last = await handle.boundingBox();
  await expect.poll(async () => {
    const box = await handle.boundingBox();
    const still = box !== null && last !== null && Math.abs(box.x - last.x) < 0.5;
    last = box;
    return still;
  }, { intervals: [100] }).toBe(true);
  return last;
}

/** The panel is open from the remembered state set above. */
async function openPanel(page: Page) {
  await expect(page.getByRole("separator", { name: "Resize panel" })).toBeVisible();
}

async function expectAligned(page: Page) {
  const bounds = await page.evaluate(() => {
    const transcript = document.querySelector<HTMLElement>(".transcript-inner")!;
    const composer = document.querySelector<HTMLElement>(".composer-box")!;
    const rect = transcript.getBoundingClientRect();
    const style = getComputedStyle(transcript);
    const box = composer.getBoundingClientRect();
    return { left: rect.left + parseFloat(style.paddingLeft), right: rect.right - parseFloat(style.paddingRight), composerLeft: box.left, composerRight: box.right };
  });
  expect(Math.abs(bounds.left - bounds.composerLeft)).toBeLessThan(1);
  expect(Math.abs(bounds.right - bounds.composerRight)).toBeLessThan(1);
}

for (const layout of ["console", "ledger", "reading"]) {
  test(`${layout} aligns the composer with the transcript through window and panel resizing`, async ({ page }) => {
    await page.evaluate((value) => { document.documentElement.dataset.workspace = value; }, layout);
    for (const width of [1600, 1200]) {
      await page.setViewportSize({ width, height: 900 });
      await expectAligned(page);
    }
    await page.setViewportSize({ width: 1600, height: 900 });
    await openPanel(page);
    const handle = page.getByRole("separator", { name: "Resize panel" });
    const box = await settledBox(handle);
    expect(box).not.toBeNull();
    await page.mouse.move(box!.x + box!.width / 2, box!.y + 120);
    await page.mouse.down();
    await page.mouse.move(box!.x - 180, box!.y + 120, { steps: 8 });
    await page.mouse.up();
    await expectAligned(page);
  });
}

test("dragging the surface divider does not select page text", async ({ page }) => {
  await openPanel(page);
  const handle = page.getByRole("separator", { name: "Resize panel" });
  const box = await settledBox(handle);
  expect(box).not.toBeNull();
  await page.evaluate(() => getSelection()?.removeAllRanges());
  await page.mouse.move(box!.x + box!.width / 2, box!.y + 120);
  await page.mouse.down();
  expect(await page.evaluate(() => document.documentElement.dataset.resizing)).toBe("panel");
  await page.mouse.move(box!.x - 180, box!.y + 300, { steps: 8 });
  expect(await page.evaluate(() => getSelection()?.toString())).toBe("");
  await page.mouse.up();
  expect(await page.evaluate(() => getSelection()?.toString())).toBe("");
  expect(await page.evaluate(() => document.documentElement.dataset.resizing)).toBeUndefined();
  const text = page.getByText("Explain how the event log resumes after a reconnect. Include the edge cases.");
  await text.dblclick();
  expect(await page.evaluate(() => getSelection()?.toString().length)).toBeGreaterThan(0);
});

for (const reducedMotion of ["reduce", "no-preference"] as const) {
  test(`the dock keeps its visible width and returns focus after maximized Escape (${reducedMotion})`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion });
    await page.setViewportSize({ width: 1160, height: 800 });
    const edge = page.getByRole("separator", { name: "Resize panel" });
    const toggle = page.locator("[data-panel-toggle]");
    await edge.press("End");
    await expect.poll(() => edge.evaluate(el => Math.abs(Number(el.getAttribute("aria-valuenow")) -
      el.parentElement!.getBoundingClientRect().width))).toBeLessThan(1);
    expect(await page.locator(".thread-main").evaluate(el => el.clientWidth)).toBeGreaterThanOrEqual(360);
    // The strip has no pointers when it is empty: open a tab so the right-click tab menu, and its Maximise panel action, exist.
    await page.getByRole("button", { name: "Open a tab" }).click();
    await page.getByRole("menuitem", { name: /^Changes/ }).click();
    await expect(page.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
    await tabMenuAction(page, "Maximise panel");
    await expect(page.locator(".thread-main")).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(toggle).toBeFocused();
    await expect(page.locator(".context")).toHaveCount(0);
    await toggle.press("Enter");
    await expect(edge).toBeVisible();
    await expect(page.locator(".thread-main")).toBeVisible();
  });
}
