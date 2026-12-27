import { expect, test } from "@playwright/test";

test("large interface scale keeps Sidebar display options and its submenu inside a short window", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 360 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
      welcomeDone: true, foldersNotice: false, projectFolders: true,
      typography: { uiFont: "", uiSize: 20, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 },
    }));
  });
  await page.goto("/__mock/scenario/crew-goals?to=/%23/new/p-app");
  const trigger = page.getByRole("button", { name: "Sidebar display options" });
  await trigger.press("Enter");
  await expect(page.locator("html")).toHaveCSS("zoom", "1.25");
  const menu = page.getByRole("menu", { name: "Sidebar display options" });
  await expect(menu).toBeVisible();
  await expect(menu).toBeInViewport({ ratio: 1 });
  const grouping = menu.getByRole("menuitem", { name: "Project grouping", exact: true });
  await expect(grouping).toBeFocused();
  await page.keyboard.press("ArrowRight");
  const submenu = page.getByRole("menu", { name: "Project grouping" });
  await expect(submenu).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("Escape");
  await expect(grouping).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
});
