import { expect, test, type Page } from "@playwright/test";
import { openPanelTab, send, settled, startProject, threadIdOf, type Service } from "./service";

/**
 * The side panel's tab strip through the real service, in a real browser: the "+" launcher lists the surfaces and
 * opens each, a tab closes from its menu, the panel maximises and restores, its resize handle drags it, and a phone
 * gets a sheet with neither handle nor maximise. The fake engine only supplies a thread to hang the panel on.
 */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());

const panel = (page: Page) => page.getByRole("complementary", { name: "Thread context" });

async function freshThread(page: Page) {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:usage] panel tabs");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  return id;
}

test("the + launcher lists every surface and opens each one as a selected tab", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await freshThread(page);
  const side = await openPanelTab(page);
  await side.getByRole("button", { name: "Open a tab", exact: true }).click();
  const menu = page.getByRole("menu", { name: "Open a tab" });
  await expect(menu).toBeVisible();
  const names = await menu.getByRole("menuitem").allInnerTexts();
  for (const label of ["Changes", "Browser", "Activity", "Side chat", "Tools", "Linked threads", "Review and comments", "Open file"]) {
    expect(names.some((name) => name.startsWith(label)), `${label} is in the launcher: ${names.join(" | ")}`).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await expect(side.getByRole("button", { name: "Open a tab", exact: true })).toBeFocused();

  for (const label of ["Changes", "Browser", "Activity", "Side chat", "Tools", "Linked threads", "Review and comments"]) {
    await side.getByRole("button", { name: "Open a tab", exact: true }).click();
    await page.getByRole("menuitem", { name: label, exact: false }).first().click();
    await expect(side.getByRole("tab", { name: label, exact: true })).toHaveAttribute("aria-selected", "true");
    await expect(side.getByRole("tabpanel")).toBeVisible();
  }
  // Choosing one that is already open shows it again; it never adds a second tab.
  await side.getByRole("button", { name: "Open a tab", exact: true }).click();
  await page.getByRole("menuitem", { name: "Browser" }).click();
  await expect(side.getByRole("tab", { name: "Browser", exact: true })).toHaveCount(1);
  await expect(side.getByRole("tab", { name: "Browser", exact: true })).toHaveAttribute("aria-selected", "true");
});

test("a tab closes from its menu and can be opened again from the launcher", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await freshThread(page);
  const side = await openPanelTab(page, "Activity");
  await openPanelTab(page, "Side chat");
  await side.getByRole("button", { name: "Tab menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Close tab/ }).click();
  await expect(side.getByRole("tab", { name: "Side chat", exact: true })).toHaveCount(0);
  await expect(side.getByRole("tab", { name: "Activity", exact: true })).toBeVisible();
  await side.getByRole("button", { name: "Open a tab", exact: true }).click();
  await page.getByRole("menuitem", { name: "Side chat" }).click();
  await expect(side.getByRole("tab", { name: "Side chat", exact: true })).toHaveAttribute("aria-selected", "true");
});

test("the panel maximises and restores, and its resize handle drags it within the window", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await freshThread(page);
  const side = await openPanelTab(page, "Activity");
  const handle = side.getByRole("separator", { name: "Resize panel" });
  const start = (await side.boundingBox())?.width ?? 0;
  const grip = await handle.boundingBox();
  await page.mouse.move((grip?.x ?? 0) + 3, 300);
  await page.mouse.down();
  await page.mouse.move((grip?.x ?? 0) - 80, 300, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await side.boundingBox())?.width ?? 0).toBeGreaterThan(start + 40);
  const wide = (await side.boundingBox())?.width ?? 0;
  expect(wide).toBeLessThanOrEqual(1500 * 0.6 + 1);

  await side.getByRole("button", { name: "Maximise panel", exact: true }).click();
  await expect(side).toHaveAttribute("data-maximized", "true");
  await expect(handle).toHaveCount(0);
  await expect.poll(async () => (await side.boundingBox())?.width ?? 0).toBeGreaterThan(wide);
  await side.getByRole("button", { name: "Restore", exact: true }).click();
  await expect(side).not.toHaveAttribute("data-maximized", "true");
  await expect.poll(async () => (await side.boundingBox())?.width ?? 0).toBe(wide);
  await expect(handle).toBeVisible();
});

test("a phone shows the panel as a sheet with no resize handle and no maximise", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await freshThread(page);
  const side = await openPanelTab(page, "Activity");
  // The same open panel, on a window the width of a phone, takes the page's place as a sheet.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(side).toHaveAttribute("data-mode", "sheet");
  await expect(side.getByRole("separator", { name: "Resize panel" })).toHaveCount(0);
  await expect(side.getByRole("button", { name: "Maximise panel" })).toHaveCount(0);
  // The strip re-lays out while the window narrows, so the launcher is retried until the menu stays open.
  await expect(async () => {
    await side.getByRole("button", { name: "Open a tab", exact: true }).click({ timeout: 2_000 });
    await expect(page.getByRole("menuitem", { name: "Side chat" })).toBeVisible({ timeout: 1_000 });
  }).toPass({ timeout: 20_000 });
  await page.getByRole("menuitem", { name: "Side chat" }).click();
  await expect(side.getByRole("tab", { name: "Side chat", exact: true })).toHaveAttribute("aria-selected", "true");
  await side.getByRole("button", { name: "Close side panel" }).click();
  await expect(side).toBeHidden();
});
