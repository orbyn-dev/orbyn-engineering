import { expect, test, type Page } from "@playwright/test";

/** Settings <= 767px narrow (UX-060): replaces the sidebar with a single horizontally scrollable category strip. */
const openSettings = async (page: Page, width: number, hash = "#/settings/general") => {
  await page.setViewportSize({ width, height: 768 });
  await page.goto("/__mock/scenario/default");
  await page.goto(`/${hash}`);
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
};

for (const width of [320, 390, 640, 767]) {
  test(`settings narrow category strip stays single-tap, >= 44px, and 0px doc overflow at ${width}px`, async ({ page }) => {
    await openSettings(page, width);
    const strip = page.locator(".settings-nav-strip");
    await expect(strip).toBeVisible();
    await expect(page.locator(".settings-narrow-bar")).toHaveCount(0);
    await expect(page.locator(".settings-scrim")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Open Settings navigation" })).toHaveCount(0);
    await expect(strip.getByRole("link")).toHaveCount(8);
    await expect(strip.getByRole("link", { name: "General", exact: true })).toHaveAttribute("aria-current", "page");
    await expect(page.getByRole("button", { name: "Return to workspace" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Search settings" })).toBeVisible();

    const measured = await page.evaluate(() => {
      const nav = document.querySelector<HTMLElement>(".settings-nav-strip")!;
      const links = [...nav.querySelectorAll<HTMLElement>("a")];
      const back = document.querySelector<HTMLElement>(".settings-narrow-back")!.getBoundingClientRect();
      const searchBtn = document.querySelector<HTMLElement>(".settings-narrow-search-btn")!.getBoundingClientRect();
      const navStyle = getComputedStyle(nav);
      return {
        docOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        overflowX: navStyle.overflowX,
        scrollbarWidth: navStyle.scrollbarWidth,
        minLinkHeight: Math.min(...links.map((link) => Math.round(link.getBoundingClientRect().height))),
        backMin: Math.min(Math.round(back.width), Math.round(back.height)),
        searchMin: Math.min(Math.round(searchBtn.width), Math.round(searchBtn.height)),
      };
    });
    expect(measured.docOverflow).toBeLessThanOrEqual(0);
    expect(measured.overflowX).toBe("auto");
    expect(measured.scrollbarWidth).toBe("none");
    expect(measured.minLinkHeight).toBeGreaterThanOrEqual(44);
    expect(measured.backMin).toBeGreaterThanOrEqual(44);
    expect(measured.searchMin).toBeGreaterThanOrEqual(44);

    await strip.getByRole("link", { name: "Vault", exact: true }).click();
    await expect(page).toHaveURL(/#\/settings\/secrets$/);
    await expect(strip.getByRole("link", { name: "Vault", exact: true })).toHaveAttribute("aria-current", "page");
    await expect(page.getByRole("heading", { level: 1, name: "Vault" })).toBeVisible();
  });
}

test("settings narrow search opens cleanly inside the viewport and closes with Escape", async ({ page }) => {
  await openSettings(page, 390);
  await page.getByRole("button", { name: "Search settings" }).click();
  const search = page.getByRole("combobox", { name: "Search settings" });
  await expect(search).toBeFocused();
  await search.fill("shortcut");
  const menu = page.getByLabel("Search results");
  await expect(menu).toBeVisible();
  const menuBox = await menu.boundingBox();
  expect(menuBox).not.toBeNull();
  expect(menuBox!.x).toBeGreaterThanOrEqual(0);
  expect(menuBox!.x + menuBox!.width).toBeLessThanOrEqual(390);
  await expect(menu.getByRole("option", { name: "System & Shortcuts", exact: true })).toBeVisible();
  await search.press("Escape");
  await expect(menu).toHaveCount(0);
  await search.press("Escape");
  await expect(search).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Search settings" })).toBeFocused();
});

test("resizing past 767 px restores the docked sidebar", async ({ page }) => {
  await openSettings(page, 767);
  await expect(page.locator(".settings-nav-strip")).toBeVisible();
  await page.setViewportSize({ width: 768, height: 768 });
  await expect(page.locator(".settings-nav-strip")).toHaveCount(0);
  const side = page.locator(".settings-side");
  await expect(side).toBeVisible();
  expect(await side.evaluate((element) => getComputedStyle(element).position)).toBe("relative");
});

test("desktop settings navigation remains vertical", async ({ page }) => {
  await openSettings(page, 1024);
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  await expect(nav.getByRole("link").first()).toBeVisible();
  expect(await nav.evaluate((element) => getComputedStyle(element).flexDirection)).toBe("column");
  expect(await nav.evaluate((element) => getComputedStyle(element).scrollbarWidth)).toBe("none");
  expect(await page.locator(".settings-side").evaluate((element) => getComputedStyle(element).overflowY)).toBe("visible");
  await expect(page.locator(".settings-nav-strip")).toHaveCount(0);
});

test("the wide panel draws its headings and rows at the designed sizes, and keeps the open page in view", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 600 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/settings/maintenance");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  const open = nav.getByRole("link", { name: "System & Shortcuts" });
  await expect(open).toHaveAttribute("aria-current", "page");
  // The list is taller than this window, so it scrolls itself while Return to workspace and Search stay put.
  await expect(open).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole("combobox", { name: "Search settings" })).toBeInViewport({ ratio: 1 });
  const drawn = await nav.evaluate((element) => {
    const size = (one: Element) => ({ height: Math.round(one.getBoundingClientRect().height), font: getComputedStyle(one).fontSize });
    const links = [...element.querySelectorAll("a")];
    return {
      panel: Math.round(element.closest(".settings-side")!.getBoundingClientRect().width),
      rows: [...new Set(links.map((link) => JSON.stringify(size(link))))],
      clipped: links.filter((link) => link.scrollWidth > link.clientWidth).map((link) => link.textContent),
      icon: links[0]!.querySelector("svg")!.getBoundingClientRect().width,
      heading: null,
    };
  });
  expect(drawn).toEqual({ panel: 224, rows: ['{"height":32,"font":"13px"}'], clipped: [], icon: 16, heading: null });
});
