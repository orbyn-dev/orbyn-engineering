import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * K55: The sidebar shows six groups. Crew is on by default and Account stays out while its gate is off.
 * Each page has its own address that opens it, a sub-page shows the
 * breadcrumb Settings › Page › Sub-page, an unknown page opens General with its own note, a page that is off opens General with
 * the "off on this device" note, and an address that names a row scrolls it to the middle, focuses it and rings it.
 */

let service: Service;
test.beforeAll(async () => { ({ service } = await startProject({ fakeEngines: true })); });
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const settings = (page: Page) => page.getByRole("region", { name: "Settings" });
const nav = (page: Page) => settings(page).getByRole("navigation", { name: "Settings sections" });

test("six settings groups expose all 19 enabled pages and every address opens its page", async ({ page }) => {
  test.setTimeout(150_000);
  await page.goto(`${service.page}#/settings/general`);
  await expect(nav(page)).toBeVisible({ timeout: 30_000 });
  const groups = nav(page).getByRole("link");
  await expect(groups).toHaveText(["General", "Chat & Code", "Projects", "Crew & automation", "Connections & access", "Account & usage"]);
  const pages = settings(page).getByRole("navigation", { name: "Settings pages" });
  const hrefs: string[] = [];
  for (const group of await groups.all()) {
    await group.click();
    await expect(group).toHaveAttribute("aria-current", "page");
    const links = pages.locator('a[href^="#/settings/"]');
    hrefs.push(...await links.evaluateAll((items) => items.map((item) => item.getAttribute("href")!)));
  }
  expect(hrefs).toHaveLength(19);
  expect(new Set(hrefs).size).toBe(19);
  expect(hrefs.some((href) => href.endsWith("/connections"))).toBe(true);
  expect(hrefs.some((href) => href.endsWith("/crew"))).toBe(true);
  expect(hrefs.some((href) => href.endsWith("/account"))).toBe(false);
  for (const href of hrefs) {
    await page.goto(`${service.page}${href.startsWith("#") ? "" : "/"}${href}`);
    await expect(pages.locator('a[aria-current="page"]')).toHaveAttribute("href", href);
    await expect(settings(page).getByRole("heading", { level: 1 })).toBeVisible();
    await expect(settings(page).getByText(/There is no setting called/)).toHaveCount(0);
    await expect(settings(page).getByText(/That page is off on this device/)).toHaveCount(0);
  }
});

test("a sub-page shows its breadcrumb, and an unknown or switched-off page opens General with its own note", async ({ page }) => {
  await page.goto(`${service.page}#/settings/appearance/theme-editor`);
  const crumbs = settings(page).getByRole("navigation", { name: "Breadcrumb" });
  await expect(crumbs).toBeVisible({ timeout: 30_000 });
  await expect(crumbs.getByRole("link", { name: "Settings" })).toBeVisible();
  await expect(crumbs.getByRole("link", { name: "Appearance" })).toBeVisible();
  await expect(crumbs).toContainText("Theme editor");

  await page.goto(`${service.page}#/settings/no-such-page`);
  await expect(settings(page).getByText(/There is no setting called “no-such-page”/)).toBeVisible();
  await expect(settings(page).getByRole("heading", { level: 1, name: "General" })).toBeAttached();

  // Account is off on this device, which is not the same as not existing.
  await page.goto(`${service.page}#/settings/account`);
  await expect(settings(page).getByText(/That page is off on this device/)).toBeVisible();
  await expect(settings(page).getByText(/There is no setting called/)).toHaveCount(0);
});

test("an address that names a row scrolls it into view, focuses and rings it, and a click takes the ring away", async ({ page }) => {
  await page.goto(`${service.page}#/settings/chat/search-engine`);
  const row = page.locator("#chat-search-engine");
  await expect(row).toHaveAttribute("data-anchored", "true", { timeout: 30_000 });
  await expect(row).toBeFocused();
  const box = await row.boundingBox();
  const view = page.viewportSize()!;
  expect(box && box.y >= 0 && box.y + box.height <= view.height).toBe(true);
  // No timer: it stays, and a click elsewhere takes it away.
  await page.waitForTimeout(800);
  await expect(row).toHaveAttribute("data-anchored", "true");
  await page.mouse.click(1200, 450);
  await expect(row).not.toHaveAttribute("data-anchored", "true");

  // A row the page does not have opens the page and rings nothing.
  await page.goto(`${service.page}#/settings/chat/no-such-row`);
  await expect(settings(page).getByRole("heading", { level: 1, name: "Chat" })).toBeAttached();
  await expect(page.locator("[data-anchored='true']")).toHaveCount(0);
});
