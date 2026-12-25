import { expect, test, type Page } from "@playwright/test";

/** Settings · 640px narrow (settings-sidebar-narrow, Pass 643): the synced 260px Settings sidebar is a drawer over a
 * scrim, opened from the work area's Open Settings navigation bar. */
const openSettings = async (page: Page, width: number, hash = "#/settings/general") => {
  await page.setViewportSize({ width, height: 768 });
  await page.goto("/__mock/scenario/default");
  await page.goto(`/${hash}`);
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
};

for (const width of [320, 375, 390, 640, 767]) {
  test(`settings narrow drawer opens over a scrim and closes with Escape, the scrim or a page choice at ${width}px`, async ({ page }) => {
    await openSettings(page, width);
    const bar = page.locator(".settings-narrow-bar");
    const toggle = page.getByRole("button", { name: "Open Settings navigation" });
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    await expect(bar).toBeVisible();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await expect(bar).toContainText("Settings · General");
    await expect(nav).toBeHidden();
    await expect(page.locator(".settings-scrim")).toHaveCount(0);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);

    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    await expect(nav).toBeVisible();
    await expect(page.locator(".settings-scrim")).toBeVisible();
    await expect(nav.getByRole("link", { name: "General", exact: true })).toBeFocused();
    await expect(nav.getByRole("group")).toHaveCount(3);
    await expect(page.getByRole("button", { name: "Return to workspace" })).toBeVisible();
    await expect(page.getByRole("combobox", { name: "Search settings" })).toBeVisible();
    const drawn = await page.evaluate(() => {
      const side = document.querySelector<HTMLElement>(".settings-side")!;
      const box = side.getBoundingClientRect();
      const links = [...document.querySelectorAll<HTMLElement>(".settings-nav a")];
      const navStyle = getComputedStyle(document.querySelector<HTMLElement>(".settings-nav")!);
      const sideStyle = getComputedStyle(side);
      const scrim = document.querySelector<HTMLElement>(".settings-scrim")!;
      const scrimStyle = getComputedStyle(scrim);
      return {
        x: box.x, width: box.width, top: box.top, bottom: box.bottom,
        viewportHeight: window.innerHeight,
        rows: [...new Set(links.map((link) => Math.round(link.getBoundingClientRect().height)))],
        columns: navStyle.flexDirection,
        navOverflow: navStyle.overflowY,
        sideOverflow: sideStyle.overflow,
        scrim: scrimStyle.backgroundColor,
        scrimCovers: (() => { const r = scrim.getBoundingClientRect(); return r.top <= box.top && r.bottom >= box.bottom && r.width >= window.innerWidth; })(),
      };
    });
    expect(drawn.x).toBe(0);
    expect(Math.round(drawn.width)).toBe(224);
    expect(drawn.width).toBeLessThanOrEqual(width * 0.82 + 1);
    expect(Math.round(drawn.bottom - drawn.top)).toBeGreaterThanOrEqual(drawn.viewportHeight - 45);
    expect(drawn.rows).toEqual([32]);
    expect(drawn.columns).toBe("column");
    expect(drawn.navOverflow).toBe("auto");
    expect(drawn.sideOverflow).toBe("visible");
    expect(drawn.scrim).not.toBe("rgba(0, 0, 0, 0)");
    expect(drawn.scrimCovers).toBe(true);

    await page.keyboard.press("Escape");
    await expect(nav).toBeHidden();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await expect(toggle).toBeFocused();

    await toggle.click();
    await page.locator(".settings-scrim").click({ position: { x: width - 8, y: 200 } });
    await expect(nav).toBeHidden();
    await expect(toggle).toBeFocused();

    await toggle.click();
    await nav.getByRole("link", { name: "Appearance", exact: true }).click();
    await expect(page).toHaveURL(/#\/settings\/appearance$/);
    await expect(bar).toContainText("Settings · Appearance");
    await expect(nav).toBeHidden();
    await expect(page.getByRole("heading", { level: 1, name: "Appearance" })).toBeAttached();
  });
}

test("settings narrow drawer search stays inside the drawer and fits the window", async ({ page }) => {
  await openSettings(page, 390);
  await page.getByRole("button", { name: "Open Settings navigation" }).click();
  const search = page.getByRole("combobox", { name: "Search settings" });
  await search.fill("shortcut");
  const menu = page.getByLabel("Search results");
  await expect(menu).toBeVisible();
  const menuBox = await menu.boundingBox();
  expect(menuBox).not.toBeNull();
  expect(menuBox!.x).toBeGreaterThanOrEqual(0);
  expect(menuBox!.x + menuBox!.width).toBeLessThanOrEqual(390);
  await expect(menu.getByRole("link", { name: "Keybindings", exact: true })).toBeVisible();
  await search.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(search).toBeFocused();
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  await search.press("Escape");
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeHidden();
  await expect(page.getByRole("button", { name: "Open Settings navigation" })).toBeFocused();
});

test("resizing past 767 px turns the drawer back into the docked sidebar", async ({ page }) => {
  await openSettings(page, 767);
  await page.getByRole("button", { name: "Open Settings navigation" }).click();
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  await page.setViewportSize({ width: 768, height: 768 });
  await expect(page.locator(".settings-narrow-bar")).toHaveCount(0);
  await expect(page.locator(".settings-scrim")).toHaveCount(0);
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
  await expect(page.getByRole("button", { name: "Open Settings navigation" })).toHaveCount(0);
});

test("the wide panel draws its headings and rows at the designed sizes, and keeps the open page in view", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 600 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/settings/maintenance");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  const open = nav.getByRole("link", { name: "System & About" });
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
      heading: getComputedStyle(element.querySelector(".settings-group")!).fontSize,
    };
  });
  expect(drawn).toEqual({ panel: 224, rows: ['{"height":32,"font":"13px"}'], clipped: [], icon: 16, heading: "12px" });
});
