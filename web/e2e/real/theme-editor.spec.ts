import { expect, test, type Page } from "@playwright/test";
import { startProject, toggleTerminal, type Service } from "./service";

/**
 * #4591 retired the K15 palette editor and inspector (docs/preview-inspector.md).
 * Keep legacy link recovery, live theme tokens, reload/reset and terminal interaction under the real service.
 */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true }));
});
test.afterAll(() => service?.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const settings = (page: Page) => page.getByRole("region", { name: "Settings" });
const general = (page: Page) => settings(page).getByRole("heading", { name: "General", level: 1 });
const mode = (page: Page, name: string) =>
  settings(page).getByRole("radiogroup", { name: "Theme", exact: true }).getByRole("radio", { name, exact: true });
const lightPreset = (page: Page, name: string) =>
  settings(page).getByRole("radiogroup", { name: "Light theme" }).getByRole("radio", { name, exact: true });
const appearance = (page: Page) =>
  settings(page).getByRole("navigation", { name: "On this page" }).getByRole("link", { name: "Appearance" });
const returnToWorkspace = (page: Page) => settings(page).getByRole("button", { name: "Return to workspace", exact: true });
const sidebar = (page: Page) => page.locator('nav.sidebar[aria-label="Workspace"]');

const rootToken = (page: Page, token: string) =>
  page.evaluate((name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim(), token);

const sidebarBackground = (page: Page) =>
  sidebar(page).evaluate((el) => getComputedStyle(el).backgroundColor);

async function openAppearance(page: Page) {
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await appearance(page).click();
}

test("the retired editor link opens General and leaves the workspace theme unchanged on exit", async ({ page }) => {
  await page.goto(`${service.page}#/settings/appearance/theme-editor`);
  await expect(general(page)).toBeVisible({ timeout: 30_000 });
  await expect(appearance(page)).toBeVisible();
  await expect(settings(page).getByRole("button", { name: "Inspect", exact: true })).toHaveCount(0);
  const initialToken = await rootToken(page, "--color-sidebar");
  await page.keyboard.press("Escape");
  await expect(settings(page)).toBeHidden();
  await expect(sidebar(page)).toBeVisible();

  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await expect(general(page)).toBeVisible();
  await returnToWorkspace(page).click();
  await expect(settings(page)).toBeHidden();
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", /.*/);
  expect(await rootToken(page, "--color-sidebar")).toBe(initialToken);
});

test("a light preset updates the Window token and sidebar, survives reload and resets to Orbyn Light", async ({ page }) => {
  await page.goto(`${service.page}#/settings/general`);
  await appearance(page).click();
  await mode(page, "Light").click();
  const original = lightPreset(page, "Orbyn Light");
  await expect(original).toBeChecked();
  const initialToken = await rootToken(page, "--color-sidebar");
  await returnToWorkspace(page).click();
  const initialBg = await sidebarBackground(page);
  await openAppearance(page);

  const paper = lightPreset(page, "Paper");
  await paper.click();
  await expect(paper).toBeChecked();
  await expect(page.locator("html")).toHaveAttribute("data-preset", "paper");
  await expect.poll(() => rootToken(page, "--color-sidebar")).toBe("#f4f2ec");
  await returnToWorkspace(page).click();
  await expect.poll(() => sidebarBackground(page)).toBe("rgb(244, 242, 236)");

  await page.reload();
  await expect.poll(() => sidebarBackground(page)).toBe("rgb(244, 242, 236)");
  await openAppearance(page);
  await expect(mode(page, "Light")).toBeChecked();
  await expect(paper).toBeChecked();
  expect(await rootToken(page, "--color-sidebar")).toBe("#f4f2ec");
  await original.click();
  await expect(original).toBeChecked();
  await expect(page.locator("html")).not.toHaveAttribute("data-preset", /.*/);
  await expect.poll(() => rootToken(page, "--color-sidebar")).toBe(initialToken);
  await returnToWorkspace(page).click();
  await expect.poll(() => sidebarBackground(page)).toBe(initialBg);
});

test("terminal clicks after a theme change focus the live shell without changing its selected palette", async ({ page }) => {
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

  const originalTerminal = await xterm.elementHandle();
  await openAppearance(page);
  await expect(xterm).toBeHidden();
  await mode(page, "Light").click();
  await lightPreset(page, "Mist").click();
  await expect(page.locator("html")).toHaveAttribute("data-preset", "mist");
  await returnToWorkspace(page).click();
  await expect(xterm).toBeVisible();
  expect(await xterm.evaluate((node, original) => node === original, originalTerminal)).toBe(true);
  await xterm.click();
  await expect(xterm.locator(".xterm-helper-textarea")).toBeFocused();
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", /.*/);
  await expect(page.locator("html")).toHaveAttribute("data-preset", "mist");
  expect(await rootToken(page, "--color-sidebar")).toBe("#eef1f4");
});
