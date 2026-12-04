import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { frameEvidence } from "./frame-evidence";

/**
 * kc10-notify-settings-denied-narrow: Settings > Crew > Device notifications at 640 px with the computer blocking notifications,
 * in the real app against a real orbynd. The browser's own Notification permission is the one thing set from the test (headless
 * Chromium has no system settings to deny), and the Thread notifications preference is on so the status line reaches the denied
 * sentence. At 640 px and below the row is one column, the switch stays on the left on one line, and the status line has no
 * horizontal overflow; above that the row is two columns again.
 *
 * Not covered: a real operating-system permission, the focus re-read after allowing it in System Settings, and Windows or macOS fonts.
 */

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ crewPreview: true, fakeEngines: true }));
});
test.afterAll(async () => { await service?.stop(); });

test.beforeEach(async ({ page }) => {
  test.setTimeout(60_000);
  await page.addInitScript(() => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ threadNotifications: true, crewNotifications: true }));
    Object.defineProperty(window, "Notification", {
      configurable: true,
      value: Object.assign(function Notification() {}, { permission: "denied", requestPermission: async () => "denied" }),
    });
  });
});

async function open(page: import("@playwright/test").Page, width: number) {
  await page.setViewportSize({ width, height: 900 });
  await page.goto(`${service.page}#/settings/crew`);
  const row = page.getByRole("region", { name: "Device notifications" });
  await expect(row).toBeVisible({ timeout: 30_000 });
  await expect(row.getByRole("status")).toContainText("Your computer is blocking notifications from Orbyn.");
  return row;
}

const tracks = (row: import("@playwright/test").Locator) => row.evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length);

test("at 640 px the denied row is one column, the switch sits left on one line and nothing overflows", async ({ page }) => {
  const row = await open(page, 640);
  expect(await tracks(row)).toBe(1);
  const toggle = row.getByRole("switch", { name: "Device notifications" });
  const [box, rowBox] = await Promise.all([toggle.boundingBox(), row.boundingBox()]);
  expect(box!.x - rowBox!.x).toBeLessThan(rowBox!.width / 3);
  expect(box!.height).toBeLessThan(48);
  expect(await toggle.evaluate((el) => getComputedStyle(el).whiteSpace)).toBe("nowrap");
  const statusRow = row.getByRole("status");
  const status = await statusRow.boundingBox();
  expect(status!.x + status!.width).toBeLessThanOrEqual(rowBox!.x + rowBox!.width + 1);
  // Its own text must not scroll inside it either.
  expect(await statusRow.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await frameEvidence(page, "kc10-notify-settings-denied-narrow");
});

test("above 640 px the row is two columns again", async ({ page }) => {
  const row = await open(page, 900);
  expect(await tracks(row)).toBe(2);
});
