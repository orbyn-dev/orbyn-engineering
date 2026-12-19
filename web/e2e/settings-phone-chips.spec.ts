import { expect, test } from "@playwright/test";

for (const width of [320, 375, 390]) {
  test(`settings chips wrap and remain keyboard accessible at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 768 });
    await page.goto("/__mock/scenario/default");
    await page.goto("/#/settings/general");
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    const links = nav.getByRole("link");
    await expect(links.first()).toBeVisible();
    const sizes = await nav.evaluate((element) => {
      const navBounds = element.getBoundingClientRect();
      const side = element.closest<HTMLElement>(".settings-side")!;
      const chips = [...element.querySelectorAll("a")].map((link) => {
        const box = link.getBoundingClientRect();
        return { top: box.top, bottom: box.bottom, left: box.left, right: box.right };
      });
      return {
        flexWrap: getComputedStyle(element).flexWrap,
        overflowY: getComputedStyle(element).overflowY,
        clientWidth: element.clientWidth,
        scrollWidth: element.scrollWidth,
        clientHeight: element.clientHeight,
        scrollHeight: element.scrollHeight,
        sideHeight: side.clientHeight,
        sideScrollHeight: side.scrollHeight,
        rows: new Set(chips.map((chip) => Math.round(chip.top))).size,
        navTop: navBounds.top,
        navBottom: navBounds.bottom,
        navLeft: navBounds.left,
        navRight: navBounds.right,
        chips,
        scrollbarWidth: getComputedStyle(element).scrollbarWidth,
      };
    });
    // A phone's six group chips wrap into rows instead of scrolling sideways, so every chip must fit inside the strip.
    expect(sizes.flexWrap).toBe("wrap");
    expect(sizes.overflowY).toBe("hidden");
    expect(sizes.scrollWidth).toBe(sizes.clientWidth);
    expect(sizes.scrollHeight).toBe(sizes.clientHeight);
    expect(sizes.sideScrollHeight).toBe(sizes.sideHeight);
    expect(sizes.scrollbarWidth).toBe("none");
    expect(sizes.rows).toBeGreaterThan(1);
    for (const chip of sizes.chips) {
      expect(chip.left).toBeGreaterThanOrEqual(sizes.navLeft);
      expect(chip.right).toBeLessThanOrEqual(sizes.navRight);
      expect(chip.top).toBeGreaterThanOrEqual(sizes.navTop);
      expect(chip.bottom).toBeLessThanOrEqual(sizes.navBottom);
    }
    await links.first().focus();
    const count = await links.count();
    for (let index = 1; index < count; index++) await page.keyboard.press("Tab");
    const last = links.last();
    await expect(last).toBeFocused();
    const bounds = await nav.evaluate((element) => {
      const parent = element.getBoundingClientRect();
      const child = Array.from(element.querySelectorAll("a")).at(-1)?.getBoundingClientRect();
      return { left: parent.left, right: parent.right, top: parent.top, bottom: parent.bottom, lastLeft: child?.left, lastRight: child?.right, lastTop: child?.top, lastBottom: child?.bottom, scrolled: element.scrollLeft };
    });
    expect(bounds.scrolled).toBe(0);
    expect(bounds.lastLeft).toBeGreaterThanOrEqual(bounds.left);
    expect(bounds.lastRight).toBeLessThanOrEqual(bounds.right);
    expect(bounds.lastTop).toBeGreaterThanOrEqual(bounds.top);
    expect(bounds.lastBottom).toBeLessThanOrEqual(bounds.bottom);
  });
}

test("desktop settings navigation remains vertical", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/settings/general");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  await expect(nav.getByRole("link").first()).toBeVisible();
  expect(await nav.evaluate((element) => getComputedStyle(element).flexDirection)).toBe("column");
  expect(await nav.evaluate((element) => getComputedStyle(element).scrollbarWidth)).toBe("none");
  expect(await page.locator(".settings-side").evaluate((element) => getComputedStyle(element).overflowY)).toBe("hidden");
});

test("the wide panel draws its headings and rows at the designed sizes, and keeps the open page in view", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 600 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/settings/labs");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  const open = nav.getByRole("link", { name: "Labs" });
  await expect(open).toHaveAttribute("aria-current", "page");
  // The list is taller than this window, so it scrolls itself while Return to workspace and Search stay put.
  await expect(open).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole("searchbox", { name: "Search settings" })).toBeInViewport({ ratio: 1 });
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
  expect(drawn).toEqual({ panel: 260, rows: ['{"height":32,"font":"13px"}'], clipped: [], icon: 16, heading: "12px" });
});
