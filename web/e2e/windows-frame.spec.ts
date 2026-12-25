import { expect, test, type Page } from "@playwright/test";
import { issueFixtures, trackerFixtures } from "../mock/issues.ts";

/** The Windows app's frame over the mock service: a 44px bar of its own on wide windows, with the page and the sidebar below it. */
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
  test(`the page starts below the bar with no decorative wordmark (${hash})`, async ({ page }) => {
    await openOnWindows(page, hash);
    expect((await boxOf(page, ".titlebar")).height).toBe(44);
    for (const part of [".main", ".sidebar"]) expect((await boxOf(page, part)).y, part).toBe(44);
    // Wide Issues uses a screen-reader-only title. Measure the first visible control row.
    if (hash === "#/issues") {
      await expect(page.getByRole("heading", { level: 1, name: "Issues", exact: true })).toHaveCount(1);
      await expect(page.locator(".main .iss-toolbar")).toBeVisible();
    }
    const content = hash === "#/issues" ? ".main .iss-toolbar" : ".main h1";
    expect((await boxOf(page, content)).y).toBeGreaterThanOrEqual(44);
    await expect(page.locator(".titlebar-brand, .titlebar .logo")).toHaveCount(0);
    await expect(page.locator(".titlebar")).not.toContainText("Orbyn Engineering");
    // The bar takes the sidebar's color over the sidebar and the page's color over the page.
    const color = (selector: string) => page.locator(selector).evaluate((node) => getComputedStyle(node).backgroundColor);
    const image = await page.locator(".titlebar").evaluate((node) => getComputedStyle(node).backgroundImage);
    expect(image).toContain(await color(".sidebar"));
    expect(image).toContain(await color(".main"));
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

for (const [name, width, prefs] of [["sidebar hidden", 1280, { sidebarCollapsed: true }], ["reading layout", 1280, { workspaceLayout: "reading", sidebarCollapsed: true }]] as const) {
  test(`the page starts below the bar at its own left edge (${name})`, async ({ page }) => {
    await openOnWindows(page, "#/issues", width, prefs);
    expect((await boxOf(page, ".main")).y).toBe(44);
    expect((await boxOf(page, ".main h1")).x).toBeLessThan(60);
    await page.locator("[data-sidebar-toggle]").click();
    await expect(page.locator(".sidebar")).toBeVisible();
    expect((await boxOf(page, ".sidebar")).y).toBe(44);
  });
}

// Under 1160 px the bar shares the page header's 56 px row (issue 3263): nothing sits under Menu or the window
// controls, and the title starts after the sidebar buttons.
for (const [name, width] of [["small window", 800], ["medium window", 1000]] as const) {
  test(`the bar shares the thread header's row without covering it (${name})`, async ({ page }) => {
    await openOnWindows(page, "#/threads/t-done", width);
    expect((await boxOf(page, ".main")).y).toBe(0);
    expect((await boxOf(page, ".titlebar")).height).toBe(56);
    const header = await boxOf(page, ".thread-main > .topbar");
    expect(header.y).toBe(0);
    expect(header.height).toBe(56);
    await expect(page.locator(".titlebar-brand")).toBeHidden();
    const end = await boxOf(page, ".titlebar-end");
    const actions = await boxOf(page, ".thread-main > .topbar .layout-toggles");
    expect(actions.x + actions.width).toBeLessThanOrEqual(end.x);
    const title = await boxOf(page, ".thread-main > .topbar h1");
    const toggle = await boxOf(page, "[data-sidebar-toggle]");
    expect(title.x).toBeGreaterThanOrEqual(toggle.x + toggle.width);
    // One centre line for the bar's buttons and the header's.
    expect(Math.abs(toggle.y + toggle.height / 2 - (actions.y + actions.height / 2))).toBeLessThanOrEqual(1);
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

for (const scenario of ["offline", "remote"] as const) {
  test(`desktop boot keeps a draggable caption row without a service response (${scenario})`, async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(navigator, "platform", { get: () => "Win32" });
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: { invoke: async (command: string) => {
          if (command === "plugin:window|start_dragging") document.documentElement.dataset.dragged = "true";
          return false;
        } },
      });
    });
    await page.goto(`/__mock/scenario/${scenario}?to=/%23/`);
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    for (const selector of [".titlebar-drag", ".window-controls"]) expect((await boxOf(page, selector)).height).toBe(44);
    await page.mouse.click(120, 20);
    await expect(page.locator("html")).toHaveAttribute("data-dragged", "true");
    await expect(page.getByRole("button", { name: "Minimize" })).toBeVisible();
    await expect(page.locator(".titlebar .logo, .ide-mode-switch")).toHaveCount(0);
  });
}
