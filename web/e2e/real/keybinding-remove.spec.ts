import { expect, test } from "@playwright/test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { KeybindingsView } from "../../src/generated/KeybindingsView";
import { startProject, type Service } from "./service";

/**
 * Settings › Keybindings › Remove shortcut against the real service (R8). The real service stops listing a removed built-in key, so
 * the page keeps the row as "Not set"; Undo and Reset to default both save the built-in key back, which the service lists again.
 */
let service: Service;
test.beforeAll(async () => {
  ({ service } = await startProject());
});
test.afterAll(() => service?.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1280, height: 792 }));

const rule = (view: KeybindingsView, command: string) => view.rules.find((one) => one.command === command);
const read = () => service.api<KeybindingsView>("GET", "/api/keybindings");
const row = (page: import("@playwright/test").Page, label: string) => page.getByRole("row").filter({ has: page.getByText(label, { exact: true }) });
const removeFromMenu = async (page: import("@playwright/test").Page, label: string) => {
  await page.getByRole("button", { name: `More for ${label}` }).click();
  await page.getByRole("menuitem", { name: "Remove shortcut" }).click();
};

test("Remove shortcut unbinds a built-in key, the service stops listing it, and Undo lists it again on the built-in key", async ({ page }) => {
  const before = rule(await read(), "sidebar.toggle");
  expect(before, "the service lists the built-in Toggle sidebar").toBeDefined();
  expect(before?.custom).toBe(false);
  await page.goto(`${service.page}#/settings/keybindings`);
  await removeFromMenu(page, "Toggle sidebar");

  await expect(row(page, "Toggle sidebar").getByText("Not set")).toBeVisible();
  await expect(row(page, "Toggle sidebar").getByText(/^Default: /)).toBeVisible();
  expect(rule(await read(), "sidebar.toggle"), "the service no longer lists the removed default").toBeUndefined();
  const file = join(service.dataDir, "keybindings.json");
  expect(existsSync(file), "removing a built-in shortcut writes keybindings.json").toBe(true);
  expect(readFileSync(file, "utf8")).toContain(before!.key);

  await page.getByRole("button", { name: "Undo", exact: true }).click();
  await expect(row(page, "Toggle sidebar").getByText("Not set")).toHaveCount(0);
  const back = rule(await read(), "sidebar.toggle");
  expect(back?.key).toBe(before?.key);
  // The service marks the saved-back rule custom even though it equals the built-in key; the page does not show it as custom.
  expect(back?.custom).toBe(true);
  expect(back?.default_keys).toContain(before?.key);
  await expect(row(page, "Toggle sidebar").getByText("Custom")).toHaveCount(0);
});

test("Reset to default on a Not set row saves the built-in key back through the same route", async ({ page }) => {
  const before = rule(await read(), "terminal.toggle");
  expect(before).toBeDefined();
  await page.goto(`${service.page}#/settings/keybindings`);
  await removeFromMenu(page, "Toggle terminal");
  await expect(row(page, "Toggle terminal").getByText("Not set")).toBeVisible();
  expect(rule(await read(), "terminal.toggle")).toBeUndefined();

  await page.getByRole("button", { name: "More for Toggle terminal" }).click();
  await page.getByRole("menuitem", { name: /Reset to default/ }).click();
  await expect(row(page, "Toggle terminal").getByText("Not set")).toHaveCount(0);
  const back = rule(await read(), "terminal.toggle");
  expect(back?.key).toBe(before?.key);
  expect(back?.custom).toBe(true);
  await expect(row(page, "Toggle terminal").getByText("Custom")).toHaveCount(0);
});
