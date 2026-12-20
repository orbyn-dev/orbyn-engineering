import { expect, test, type Page } from "@playwright/test";
import { startProject, toggleTerminal, type Service } from "./service";

/**
 * K15: Theme editor palette editing with the element inspector against the real service and a real browser.
 */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({}));
});
test.afterAll(() => service?.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const settings = (page: Page) => page.getByRole("region", { name: "Settings" });
const inspectButton = (page: Page) => settings(page).getByRole("button", { name: "Inspect", exact: true });
const pickerRegion = (page: Page) => page.getByRole("region", { name: "Pick a colour" });
const pickedCard = (page: Page) => page.getByRole("status", { name: "Picked colour" });
const sidebar = (page: Page) => page.locator('nav.sidebar[aria-label="Workspace"]');

const rootToken = (page: Page, token: string) =>
  page.evaluate((name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim(), token);

const sidebarBackground = (page: Page) =>
  sidebar(page).evaluate((el) => getComputedStyle(el).backgroundColor);

test("Inspect reveals the app behind Settings and cancels cleanly via Escape and Cancel", async ({ page }) => {
  await page.goto(`${service.page}#/settings/appearance/theme-editor`);
  await expect(inspectButton(page)).toBeVisible({ timeout: 30_000 });

  await inspectButton(page).click();
  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  await expect(settings(page)).toBeHidden();
  await expect(pickerRegion(page)).toBeVisible();
  await expect(pickerRegion(page)).toContainText("Click a part of the app to find its colour.");

  await page.keyboard.press("Escape");
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", /.*/);
  await expect(settings(page)).toBeVisible();
  await expect(settings(page).getByText("Nothing picked. The colours are as they were.")).toBeVisible();

  await settings(page).getByRole("button", { name: "Dismiss", exact: true }).click();
  await expect(settings(page).getByText("Nothing picked. The colours are as they were.")).toHaveCount(0);

  await inspectButton(page).click();
  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  await pickerRegion(page).getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", /.*/);
  await expect(settings(page).getByText("Nothing picked. The colours are as they were.")).toBeVisible();
  await expect(pickedCard(page)).toHaveCount(0);
});

test("picking a themed shell element selects its token, edits persist across reload, and Reset this colour restores it", async ({ page }) => {
  await page.goto(`${service.page}#/settings/appearance/theme-editor`);
  await expect(inspectButton(page)).toBeVisible({ timeout: 30_000 });

  const initialToken = await rootToken(page, "--color-sidebar");

  await inspectButton(page).click();
  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  const initialBg = await sidebarBackground(page);
  await sidebar(page).click({ position: { x: 5, y: 200 } });

  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", /.*/);
  const card = pickedCard(page);
  await expect(card).toBeVisible();
  await expect(card).toContainText("Window");
  await expect(card).toContainText("--color-sidebar");
  await expect(card.getByRole("button", { name: "Pick again", exact: true })).toBeEnabled();
  await expect(card.getByRole("button", { name: "Reset this colour", exact: true })).toBeDisabled();

  const pickedRow = settings(page).locator('.tkn[data-picked="true"]');
  await expect(pickedRow).toHaveCount(1);
  const field = pickedRow.getByRole("textbox", { name: "Window", exact: true });
  await expect(field).toBeVisible();

  await field.fill("#d8e2ec");
  await field.press("Enter");

  await expect(card.getByRole("button", { name: "Reset this colour", exact: true })).toBeEnabled();
  await expect.poll(() => rootToken(page, "--color-sidebar")).toBe("#d8e2ec");
  await inspectButton(page).click();
  await expect.poll(() => sidebarBackground(page)).toBe("rgb(216, 226, 236)");
  await page.keyboard.press("Escape");

  await page.reload();
  const reloadedField = settings(page).getByRole("textbox", { name: "Window", exact: true });
  await expect(reloadedField).toBeVisible({ timeout: 30_000 });
  await expect(reloadedField).toHaveValue("#d8e2ec");
  expect(await rootToken(page, "--color-sidebar")).toBe("#d8e2ec");
  await inspectButton(page).click();
  await expect.poll(() => sidebarBackground(page)).toBe("rgb(216, 226, 236)");
  await sidebar(page).click({ position: { x: 5, y: 200 } });
  const reset = pickedCard(page).getByRole("button", { name: "Reset this colour", exact: true });
  await expect(reset).toBeEnabled();
  await reset.click();

  await expect(reset).toBeDisabled();
  await expect(settings(page).getByRole("textbox", { name: "Window", exact: true })).toHaveValue(initialToken);
  await expect.poll(() => rootToken(page, "--color-sidebar")).toBe(initialToken);
  await inspectButton(page).click();
  await expect.poll(() => sidebarBackground(page)).toBe(initialBg);
  await page.keyboard.press("Escape");
});

test("clicking inside a thread terminal during Inspect refuses content colours without closing inspection", async ({ page }) => {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Theme inspector terminal",
  });

  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Theme inspector terminal", exact: true })).toBeVisible({ timeout: 30_000 });
  await toggleTerminal(page);
  const xterm = page.locator(".terminal-drawer-body .xterm").first();
  await expect(xterm).toBeVisible({ timeout: 30_000 });

  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await settings(page).getByRole("navigation", { name: "Settings sections" }).getByRole("link", { name: "Appearance", exact: true }).click();
  await settings(page).getByRole("button", { name: /^More appearance/ }).click();
  await settings(page).getByRole("button", { name: "Edit…", exact: true }).click();
  await expect(inspectButton(page)).toBeVisible();

  await inspectButton(page).click();
  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  await expect(xterm).toBeVisible();

  await xterm.click();

  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  await expect(pickerRegion(page)).toContainText("This colour belongs to the content, not the theme. A project’s colour is set on the project.");
  await expect(pickedCard(page)).toHaveCount(0);
  await expect(settings(page).locator(".tkn[data-picked]")).toHaveCount(0);

  await page.keyboard.press("Escape");
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", /.*/);
});
