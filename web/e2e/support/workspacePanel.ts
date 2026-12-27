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
    const first = JSON.stringify(await slots(page, "viewport"));
    await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
    return first === JSON.stringify(await slots(page, "viewport"));
  }).toBe(true);
};
/** Compare layout positions by default. Resize also waits for scrolling to settle. */
export const slots = (page: Page, coordinates: "layout" | "viewport" = "layout") =>
  page.evaluate((space) =>
    [...document.querySelectorAll<HTMLElement>(".ctx-strip [data-tab] .ctx-tab-btn, .ctx-strip .ctx-add")].map((slot) => {
      const box = (slot.closest<HTMLElement>(".ctx-tab") ?? slot).getBoundingClientRect();
      // From the strip's own left edge, so the panel sliding in or being resized doesn't count as a move.
      const left = slot.closest(".ctx-strip")!.getBoundingClientRect().x;
      // Selecting a clipped tab scrolls its list. The adjacent "+" stays fixed.
      const scroll = space === "viewport" ? 0 : (slot.closest(".ctx-tabs")?.scrollLeft ?? 0);
      return { name: slot.getAttribute("aria-label"), x: Math.round(box.x - left + scroll), w: Math.round(box.width), h: Math.round(box.height) };
    }),
    coordinates,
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

/** Right-clicks the selected panel tab to open its menu; the minimal strip has no menu button. */
export async function openTabMenu(page: Page) {
  const trigger = page.locator(".context .ctx-tab[data-selected] [role=tab]").first();
  const menu = page.getByRole("menu", { name: "Tab menu" });
  await expect(trigger).toBeVisible();
  for (let attempt = 0; attempt < 3; attempt += 1) {
    await trigger.click({ button: "right" });
    try {
      await menu.waitFor({ state: "visible", timeout: 1500 });
      return;
    } catch {
      // A late layout change can dismiss the menu as it opens; the next right-click reopens it.
    }
  }
  await expect(menu).toBeVisible();
}

/** Runs a tab menu action (Maximise panel, Restore, Close all tabs) from the selected tab's right-click menu. */
export async function tabMenuAction(page: Page, action: string | RegExp) {
  for (let attempt = 0; attempt < 3; attempt += 1) {
    await openTabMenu(page);
    try {
      await page.getByRole("menuitem", { name: action }).click({ timeout: 3000 });
      return;
    } catch (error) {
      if (attempt === 2) throw error;
      await page.getByRole("menu", { name: "Tab menu" }).waitFor({ state: "hidden", timeout: 1000 }).catch(() => {});
    }
  }
}
