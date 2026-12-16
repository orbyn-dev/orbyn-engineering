import { expect, test, type Page } from "@playwright/test";
import { issueFixtures, trackerFixtures } from "../mock/issues.ts";

/** The Windows app's frame over the mock service: a 40px bar of its own, with the page and the sidebar below it. */
async function openOnWindows(page: Page, hash: string, width = 1280, prefs: Record<string, unknown> = {}) {
  await page.addInitScript((value) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(value)), prefs);
  await page.setViewportSize({ width, height: 880 });
  await page.route("**/api/shell", async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), attached: true } });
  });
  await page.route("**/api/info", async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), platform: "windows" } });
  });
  const issues = issueFixtures().filter((one) => one.state.category === "open");
  await page.route((url) => url.pathname === "/api/issues/trackers", (route) => route.fulfill({ json: trackerFixtures() }));
  await page.route((url) => url.pathname === "/api/issues", (route) => route.fulfill({ json: { issues, counts: { open: issues.length, closed: 2 }, failed: [], next_cursors: {} } }));
  await page.goto("/__mock/scenario/default");
  await page.goto(`/${hash}`);
  await expect(page.locator("html")).toHaveAttribute("data-window-frame", "windows");
  await expect(page.locator(".main h1").first()).toBeVisible();
}

const boxOf = async (page: Page, selector: string) => {
  const box = await page.locator(selector).first().boundingBox();
  if (!box) throw new Error(`${selector} is not on the page`);
  return box;
};

for (const hash of ["#/issues", "#/pulls", "#/usage", "#/tasks", "#/skills", "#/threads/t-done"]) {
  test(`the page starts below the bar and the name is centered (${hash})`, async ({ page }) => {
    await openOnWindows(page, hash);
    expect((await boxOf(page, ".titlebar")).height).toBe(40);
    for (const part of [".main", ".sidebar"]) expect((await boxOf(page, part)).y, part).toBe(40);
    expect((await boxOf(page, ".main h1")).y).toBeGreaterThanOrEqual(40);
    const brand = await boxOf(page, ".titlebar-brand");
    expect(brand.x + brand.width / 2).toBeCloseTo(640, 0);
    await expect(page.locator(".titlebar-brand")).toHaveText("Orbyn Engineering");
    // One color across the bar and the sidebar.
    const color = (selector: string) => page.locator(selector).evaluate((node) => getComputedStyle(node).backgroundColor);
    expect(await color(".shell")).toBe(await color(".sidebar"));
    // Nothing scrolls the window itself.
    expect(await page.evaluate(() => document.documentElement.scrollHeight <= innerHeight)).toBe(true);
  });
}

test("the Issues list uses the larger sizes", async ({ page }) => {
  await openOnWindows(page, "#/issues");
  const size = (selector: string) => page.locator(selector).first().evaluate((node) => getComputedStyle(node).fontSize);
  expect(await size(".iss-open")).toBe("15px");
  expect(await size(".iss-sub")).toBe("13px");
  expect(await size(".nav-row")).toBe("14.5px");
  expect((await boxOf(page, ".iss-rows > li")).height).toBeGreaterThanOrEqual(56);
  expect((await boxOf(page, ".sidebar")).width).toBe(260);
});

test("a chosen sidebar width is kept, and the arrow keys start from the width on screen", async ({ page }) => {
  await openOnWindows(page, "#/issues");
  await page.getByRole("separator", { name: "Resize sidebar" }).press("ArrowRight");
  await expect.poll(async () => (await boxOf(page, ".sidebar")).width).toBe(276);
});

for (const [name, width, prefs] of [["sidebar hidden", 1280, { sidebarCollapsed: true }], ["small window", 800, {}], ["reading layout", 1280, { workspaceLayout: "reading", sidebarCollapsed: true }]] as const) {
  test(`the page starts below the bar at its own left edge (${name})`, async ({ page }) => {
    await openOnWindows(page, "#/issues", width, prefs);
    expect((await boxOf(page, ".main")).y).toBe(40);
    expect((await boxOf(page, ".main h1")).x).toBeLessThan(60);
    await page.locator("[data-sidebar-toggle]").click();
    await expect(page.locator(".sidebar")).toBeVisible();
    expect((await boxOf(page, ".sidebar")).y).toBe(40);
  });
}

test("in a browser the bar still floats and nothing is larger", async ({ page }) => {
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/issues");
  await expect(page.locator(".main h1").first()).toBeVisible();
  expect((await boxOf(page, ".main")).y).toBe(0);
  await expect(page.locator(".titlebar-brand")).toHaveCount(0);
  expect(await page.locator(".nav-row").first().evaluate((node) => getComputedStyle(node).fontSize)).toBe("13px");
});
