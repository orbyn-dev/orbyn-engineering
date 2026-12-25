import { expect, test, type Page } from "@playwright/test";

/** Settings · 640px narrow (settings-sidebar-narrow, Pass 643): the synced 224px Settings sidebar is a drawer over a
 * scrim, opened from the work area's Open Settings navigation bar. */
const openSettings = async (page: Page, width: number, hash = "#/settings/general") => {
  await page.setViewportSize({ width, height: 768 });
  await page.goto(`/__mock/scenario/default?to=${encodeURIComponent("/" + hash)}`);
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
};

for (const width of [320, 375, 390, 640]) {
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
    await expect(nav.getByRole("link")).toHaveText([
      "General", "Crew & Bots", "Orbyn Harness", "Providers & Models",
      "Permissions & Safety", "Vault", "Usage & Budgets", "System & Shortcuts",
    ]);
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
    await nav.getByRole("link", { name: "Vault", exact: true }).click();
    await expect(page).toHaveURL(/#\/settings\/secrets$/);
    await expect(bar).toContainText("Settings · Vault");
    await expect(nav).toBeHidden();
    await expect(page.getByRole("heading", { level: 1, name: "Vault" })).toBeAttached();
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
  await expect(menu.getByRole("option", { name: "System & Shortcuts", exact: true })).toBeVisible();
  await search.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(search).toBeFocused();
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  await search.press("Escape");
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeHidden();
  await expect(page.getByRole("button", { name: "Open Settings navigation" })).toBeFocused();
});

test("keyboard search preserves composition and reveals the active result in a short drawer", async ({ page }) => {
  await openSettings(page, 320);
  // The layout viewport of a 1280 × 960 window at 400% zoom.
  await page.setViewportSize({ width: 320, height: 240 });
  const toggle = page.getByRole("button", { name: "Open Settings navigation" });
  await toggle.press("ControlOrMeta+f");
  const search = page.getByRole("combobox", { name: "Search settings" });
  await expect(search).toBeFocused();
  await search.fill("short");
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Input.imeSetComposition", { text: "cut", selectionStart: 3, selectionEnd: 3 });
  await expect(search).toHaveValue("shortcut");
  const options = page.getByRole("listbox", { name: "Search results" }).getByRole("option");
  await expect(options.first()).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Escape");
  await expect(search).toHaveValue("shortcut");
  await expect(options.first()).toHaveAttribute("aria-selected", "true");
  await cdp.send("Input.insertText", { text: "cut" });
  await cdp.detach();

  await search.press("ArrowUp");
  const last = page.getByRole("option", { name: "System & Shortcuts", exact: true });
  await expect(last).toHaveAttribute("aria-selected", "true");
  await expect(last).toBeInViewport({ ratio: 1 });
  await last.click({ trial: true });
  await expect(search).toBeFocused();
  await search.press("Escape");
  await expect(search).toHaveValue("");
  await search.press("Escape");
  await expect(toggle).toBeFocused();
  await toggle.click({ trial: true });
});

test("stationary pointers and resizing keep the keyboard search choice", async ({ page }) => {
  await openSettings(page, 1024);
  const search = page.getByRole("combobox", { name: "Search settings" });
  const last = page.getByRole("option", { name: "System & Shortcuts", exact: true });
  await search.fill("shortcut");
  await last.hover();
  await expect(last).toHaveAttribute("aria-selected", "true");
  await search.press("Escape");
  await expect(last).toBeHidden();

  // Reopen under the same pointer. ArrowUp should wrap from the first result.
  await search.fill("shortcut");
  await expect(last).toBeInViewport();
  await expect(page.getByRole("option").first()).toHaveAttribute("aria-selected", "true");
  await search.press("ArrowUp");
  await expect(last).toHaveAttribute("aria-selected", "true");
  const toggle = page.getByRole("button", { name: "Open Settings navigation" });
  for (const width of [640, 320, 641]) {
    await page.setViewportSize({ width, height: width === 320 ? 240 : 480 });
    if (width <= 640) await expect(toggle).toHaveAttribute("aria-expanded", "true");
    else await expect(toggle).toHaveCount(0);
    await expect(search).toBeFocused();
    await expect(search).toHaveValue("shortcut");
    await expect(last).toHaveAttribute("aria-selected", "true");
    await expect(last).toBeInViewport({ ratio: 1 });
  }
  await search.press("ArrowDown");
  await expect(page.getByRole("option").first()).toHaveAttribute("aria-selected", "true");
});

test("resizing past 640 px turns the drawer back into the docked sidebar", async ({ page }) => {
  await openSettings(page, 640);
  await page.getByRole("button", { name: "Open Settings navigation" }).click();
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  await page.setViewportSize({ width: 641, height: 768 });
  await expect(page.locator(".settings-narrow-bar")).toHaveCount(0);
  await expect(page.locator(".settings-scrim")).toHaveCount(0);
  const side = page.locator(".settings-side");
  await expect(side).toBeVisible();
  expect(await side.evaluate((element) => getComputedStyle(element).position)).toBe("relative");
  await page.setViewportSize({ width: 639, height: 768 });
  await expect(page.getByRole("navigation", { name: "Settings sections" })).toBeHidden();
  await expect(page.getByRole("button", { name: "Open Settings navigation" })).toHaveAttribute("aria-expanded", "false");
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

test("the wide panel draws its rows at the designed sizes, and keeps the open page in view", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 360 });
  await page.goto("/__mock/scenario/default?to=/%23/settings/maintenance");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  const open = nav.getByRole("link", { name: "System & Shortcuts" });
  await expect(open).toHaveAttribute("aria-current", "page");
  // The list is taller than this window, so it scrolls itself while Return to workspace and Search stay put.
  expect(await nav.evaluate((element) => element.scrollHeight > element.clientHeight)).toBe(true);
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
      count: links.length,
    };
  });
  expect(drawn).toEqual({ panel: 224, rows: ['{"height":32,"font":"13px"}'], clipped: [], icon: 16, count: 8 });
});
