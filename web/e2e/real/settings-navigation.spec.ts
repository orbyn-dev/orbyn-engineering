import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/** K55: verify canonical navigation, saved links, missing pages and focused rows. */
let service: Service;
test.beforeAll(async () => { ({ service } = await startProject({ fakeEngines: true })); });
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const settings = (page: Page) => page.getByRole("region", { name: "Settings" });
const nav = (page: Page) => settings(page).getByRole("navigation", { name: "Settings sections" });

test("the three Settings groups link to all eight sections in order", async ({ page }) => {
  test.setTimeout(150_000);
  await page.goto(`${service.page}#/settings/general`);
  const sidebar = nav(page);
  await expect(sidebar.getByRole("heading", { level: 2 })).toHaveText(["Preferences", "Workspace", "Access & system"]);
  const pages = [
    ["general", "General"], ["keybindings", "Keybindings"], ["crew", "Crew & Bots"],
    ["providers", "Providers & Models"], ["projects", "Projects"], ["safety", "Permissions & Safety"],
    ["secrets", "Vault"], ["maintenance", "System"],
  ] as const;
  await expect(sidebar.getByRole("link")).toHaveText(pages.map(([, title]) => title));
  for (const [section, title] of pages) {
    const href = `#/settings/${section}`;
    const link = sidebar.getByRole("link", { name: title, exact: true });
    await expect(link).toHaveAttribute("href", href);
    await link.click();
    await expect(page).toHaveURL((url) => url.hash === href);
    await expect(sidebar.locator('a[aria-current="page"]')).toHaveAttribute("href", href);
    await expect(settings(page).getByRole("heading", { level: 1, name: title, exact: true })).toBeVisible();
    await expect(settings(page).getByText(/There is no setting called|This setting is unavailable/)).toHaveCount(0);
  }
});

test("saved Appearance and Account addresses redirect while an unknown page explains the fallback", async ({ page }) => {
  await page.goto(`${service.page}#/settings/appearance/theme-editor`);
  await expect(page).toHaveURL((url) => url.hash === "#/settings/general");
  await expect(settings(page).getByRole("heading", { level: 1, name: "General" })).toBeVisible();

  await page.goto(`${service.page}#/settings/no-such-page`);
  await expect(settings(page).getByText(/There is no setting called “no-such-page”/)).toBeVisible();
  await expect(settings(page).getByRole("heading", { level: 1, name: "General" })).toBeVisible();

  await page.goto(`${service.page}#/settings/account`);
  await expect(page).toHaveURL((url) => url.hash === "#/settings/maintenance");
  await expect(settings(page).getByRole("heading", { level: 1, name: "System" })).toBeVisible();
  await expect(settings(page).getByText(/There is no setting called/)).toHaveCount(0);
});

test("an address that names a row scrolls it into view, focuses and rings it, and a click takes the ring away", async ({ page }) => {
  await page.goto(`${service.page}#/settings/chat/word-wrap`);
  const row = page.locator("#chat-word-wrap");
  await expect(row).toHaveAttribute("data-anchored", "true", { timeout: 30_000 });
  await expect(row).toBeFocused();
  await expect(page.getByRole("switch", { name: "Name new threads automatically" })).toBeVisible();
  await expect(row).toBeInViewport({ ratio: 1 });

  // Once the user scrolls, another layout change must not pull them back to the linked row.
  await row.hover();
  await page.mouse.wheel(0, -2000);
  await expect(row).not.toBeInViewport();
  await page.setViewportSize({ width: 1400, height: 680 });
  await expect(settings(page).getByRole("heading", { name: "Composer & reading (this device)" })).not.toBeInViewport();
  await expect(row).not.toBeInViewport();
  await expect(row).toHaveAttribute("data-anchored", "true");
  await settings(page).getByRole("heading", { level: 1, name: "General" }).click();
  await expect(row).not.toHaveAttribute("data-anchored", "true");

  // A row the page does not have opens the page and rings nothing.
  await page.goto(`${service.page}#/settings/chat/no-such-row`);
  await expect(settings(page).getByRole("heading", { level: 1, name: "General" })).toBeVisible();
  await expect(settings(page).getByText("This setting is unavailable. Showing General instead.")).toBeVisible();
  await expect(page.locator("[data-anchored='true']")).toHaveCount(0);
});
