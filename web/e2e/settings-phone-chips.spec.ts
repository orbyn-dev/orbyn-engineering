import { expect, test } from "@playwright/test";

test("settings navigation at 390 px is the 260px drawer over a scrim", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 768 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/settings/general");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  await expect(nav).toBeHidden();
  const toggle = page.getByRole("button", { name: "Open Settings navigation" });
  await toggle.click();
  await expect(nav).toBeVisible();
  await expect(page.locator(".settings-scrim")).toBeVisible();
  expect(await page.locator(".settings-side").evaluate((el) => Math.round(el.getBoundingClientRect().width))).toBe(260);
  expect(await nav.evaluate((el) => getComputedStyle(el).flexDirection)).toBe("column");
  await page.locator(".settings-scrim").click({ position: { x: 300, y: 200 } });
  await expect(nav).toBeHidden();
});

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
