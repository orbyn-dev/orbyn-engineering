import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * The app data notice (web/src/product/dataNotice/appDataNotice.txt, #2430) in the real app against a real orbynd: reach Settings > System from Welcome or
 * follow the legacy About link. The notice names the browser and WebView storage the interface uses (localStorage, with Terminal input
 * history and its limits, and sessionStorage for the service token) next to the service's data folder. The button flips to Hide and
 * the notice closes again.
 *
 * Not covered: that the notice matches every key the app writes (the unit test over the text owns the wording), and the legal status
 * of the notice (it records the owner's approval, which is asserted here only as present).
 */

let service: Service;

test.beforeAll(async () => { ({ service } = await startProject({ fakeEngines: true })); });
test.afterAll(async () => { await service?.stop(); });

async function readNotice(page: import("@playwright/test").Page) {
  const notice = page.locator("pre").filter({ hasText: "APP DATA-HANDLING NOTICE" });
  await expect(notice).toBeVisible();
  await expect(notice).toContainText("APPROVED AS AN APP DATA-HANDLING NOTICE");
  await expect(notice).toContainText("Browser and WebView storage");
  await expect(notice).toContainText("localStorage");
  await expect(notice).toContainText("Terminal input");
  await expect(notice).toContainText("500 entries per terminal and 50 terminal histories");
  await expect(notice).toContainText("sessionStorage");
  await expect(notice).toContainText("session token for this browser session");
  await expect(notice).toContainText("ORBYN_DATA_DIR overrides that folder");
}

test("from Welcome, Settings > System opens the storage notice and keeps keyboard focus on close", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${service.page}#/welcome`);
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering", level: 1 })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator("pre").filter({ hasText: "APP DATA-HANDLING NOTICE" })).toHaveCount(0);
  await page.getByRole("navigation", { name: "Workspace" }).getByRole("link", { name: "Settings", exact: true }).click();
  await page.getByRole("navigation", { name: "Settings sections" }).getByRole("link", { name: "System", exact: true }).click();
  const open = page.getByRole("button", { name: "Read the app data notice" });
  await expect(open).toHaveAttribute("aria-expanded", "false");
  await open.press("Enter");
  await readNotice(page);
  const hide = page.getByRole("button", { name: "Hide the app data notice" });
  await expect(hide).toHaveAttribute("aria-expanded", "true");
  await expect(hide).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(open).toHaveAttribute("aria-expanded", "false");
  await expect(open).toBeFocused();
  await expect(page.locator("pre").filter({ hasText: "APP DATA-HANDLING NOTICE" })).toHaveCount(0);
});

test("the legacy About link opens the same notice from its row", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${service.page}#/settings/about`);
  const row = page.getByText("App data notice", { exact: true });
  await expect(row).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: "Read the app data notice" }).click();
  await readNotice(page);
});
