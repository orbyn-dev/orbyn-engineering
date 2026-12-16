import { expect, type Page } from "@playwright/test";

export async function openPanel(page: Page) {
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await page.getByRole("button", { name: "Show side panel" }).click();
  // The panel has no tab yet, so its strip is the + alone.
  await expect(page.getByRole("button", { name: "Open a tab" })).toBeVisible();
  // The panel slides in; wait until its left edge stops moving.
  await expect
    .poll(() =>
      page.locator(".context").evaluate(
        (panel) =>
          new Promise<boolean>((resolve) => {
            const x = panel.getBoundingClientRect().x;
            requestAnimationFrame(() => requestAnimationFrame(() => resolve(panel.getBoundingClientRect().x === x)));
          }),
      ),
    )
    .toBe(true);
}
/** Sets the panel's width, past the 320px the resizer allows, to see the strip at the widths the designs draw. */
export const resize = async (page: Page, width: number) => {
  await page.locator(".context").evaluate((panel, w) => {
    (panel as HTMLElement).style.minWidth = "0";
    (panel as HTMLElement).style.width = `${w}px`;
  }, width);
  // The strip refits on the next resize observation; wait for the layout to stop changing.
  await expect.poll(async () => {
    const first = JSON.stringify(await slots(page));
    await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
    return first === JSON.stringify(await slots(page));
  }).toBe(true);
};
/** The left edge and width of each visible tab slot, plus the "..." and "+" buttons, by name. */
export const slots = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>(".ctx-strip [data-tab] .ctx-tab-btn, .ctx-strip .ctx-more, .ctx-strip .ctx-add")].map((slot) => {
      const box = (slot.closest<HTMLElement>(".ctx-tab") ?? slot).getBoundingClientRect();
      // From the strip's own left edge, so the panel sliding in or being resized doesn't count as a move.
      const left = slot.closest(".ctx-strip")!.getBoundingClientRect().x;
      return { name: slot.getAttribute("aria-label"), x: Math.round(box.x - left), w: Math.round(box.width), h: Math.round(box.height) };
    }),
  );

/** The side panel starts with no tab: opens these from the + launcher, the way a person does. */
export async function openTabs(page: Page, names: string[]) {
  for (const name of names) {
    await page.getByRole("button", { name: "Open a tab" }).click();
    await page.getByRole("menuitem", { name }).click();
    await expect(page.getByRole("tab", { name, exact: true })).toHaveAttribute("aria-selected", "true");
  }
}
export const FIVE = ["Changes", "Browser", "Review", "Activity", "Tools"];

export const openHero = async (page: Page, animationMs: number) => {
  await page.addInitScript(
    (ms) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelAnimationMs: ms })),
    animationMs,
  );
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-empty");
  await expect(page.getByRole("heading", { name: /What should we build/ })).toBeVisible();
};

export const send = async (page: Page, text: string) => {
  const box = page.getByRole("textbox", { name: /^Message/ });
  await box.fill(text);
  await box.press("Enter");
};
