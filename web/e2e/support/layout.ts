import { expect, type Locator, type Page } from "@playwright/test";

export type Box = { x: number; y: number; width: number; height: number };

export async function boxOf(locator: Locator): Promise<Box> {
  const box = await locator.boundingBox();
  expect(box, "the element has a box").not.toBeNull();
  return box!;
}

export async function noHorizontalOverflow(page: Page, selector: string) {
  const widths = await page.locator(selector).first().evaluate((element) => ({
    scroll: element.scrollWidth,
    client: element.clientWidth,
  }));
  expect(widths.scroll, `${selector} scrolls sideways`).toBeLessThanOrEqual(widths.client);
}

export async function expectDialogFits(dialog: Locator, selector: string) {
  const clipped = await dialog.evaluate((root, innerSelector) => {
    const boxes = [root, ...root.querySelectorAll(innerSelector)];
    return boxes.filter((box) => {
      const rect = box.getBoundingClientRect();
      return rect.left < -1 || rect.right > innerWidth + 1 || box.scrollWidth > box.clientWidth + 1;
    }).map((box) => box.className || box.tagName);
  }, selector);
  expect(clipped).toEqual([]);
}
