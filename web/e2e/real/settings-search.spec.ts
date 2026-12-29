import { expect, test } from "@playwright/test";
import { startService } from "./service";

test("exact setting search reveals its row and saves through the real service", async ({ page }, info) => {
  const service = await startService();
  try {
    await service.api("POST", "/api/workspace/setup", {});
    await page.goto(`${service.page}#/settings/general`);
    const search = page.getByRole("combobox", { name: "Search settings" });
    await search.fill("Branch prefix"); // Neither this label nor 'prefix' occurred in the old section keywords.
    await page.getByRole("option", { name: "Branch prefix · Providers & Models", exact: true }).click();
    await expect(page).toHaveURL(/#\/settings\/providers\/branch-prefix$/);
    await expect(page.getByRole("tab", { name: "Worktrees" })).toHaveAttribute("aria-selected", "true");
    const row = page.locator("#source-control-branch-prefix");
    await expect(row).toBeVisible();
    await expect(row).toBeFocused();
    const prefix = page.getByRole("textbox", { name: "Branch prefix", exact: true });
    await prefix.fill("search-proof");
    await prefix.press("Tab");
    type Preference = { key: string; value: unknown };
    await expect.poll(async () => (await service.api<Preference[]>("GET", "/api/preferences")).find((entry) => entry.key === "branch_name_prefix")?.value).toBe("search-proof");
    await page.screenshot({ path: info.outputPath("settings-search-desktop.png") });
    await page.reload();
    await search.fill("Branch prefix");
    await page.getByRole("option", { name: "Branch prefix · Providers & Models", exact: true }).click();
    await expect(prefix).toHaveValue("search-proof");
    await expect(row).toBeFocused();
    await page.setViewportSize({ width: 720, height: 480 });
    await page.getByRole("button", { name: "Search settings", exact: true }).click();
    await expect(search).toBeFocused();
    await search.fill("Command line tool");
    await expect(page.getByLabel("Search results").getByRole("status").getByText("No settings found", { exact: true })).toBeVisible();
    await search.fill("Branch prefix");
    await page.getByRole("option", { name: "Branch prefix · Providers & Models", exact: true }).click();
    await expect(row).toBeFocused();
    await page.screenshot({ path: info.outputPath("settings-search-narrow.png") });
  } finally {
    await service.stop();
  }
});
