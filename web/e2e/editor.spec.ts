import { expect, test, type Page } from "@playwright/test";
import { openPanelTab } from "./real/workspace/contextPanel";
import { openTabMenu } from "./support/workspacePanel";

/** Changes opens a read-only Chat preview. Follow its handoff to edit the same file in Code. */
const workspace = (page: Page) => page.getByRole("region", { name: "Code workspace" });
const code = (page: Page) => workspace(page).getByRole("textbox", { name: "Cargo.toml", exact: true });
const tab = (page: Page) => workspace(page).getByRole("tab", { name: "Cargo.toml", exact: true });
const save = (page: Page) => workspace(page).getByRole("button", { name: "Save file", exact: true });
const unsaved = (page: Page) => workspace(page).getByRole("button", { name: "Close Cargo.toml, unsaved changes" });

async function editInCode(page: Page) {
  await page.getByRole("button", { name: "Edit in Code", exact: true }).click();
  await expect(tab(page)).toHaveAttribute("aria-selected", "true");
  await expect(code(page)).toBeVisible();
}

test.beforeEach(async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.route(/\/api\/threads\/t-done\/diff(?:\?|$)/, (route) => route.fulfill({
    json: [{ path: "Cargo.toml", patch: "@@ -0,0 +1 @@\n+[package]\n", status: "added", additions: 1, deletions: 0 }],
  }));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const panel = await openPanelTab(page, "Changes");
  await panel.locator('[data-diff-row="Cargo.toml"]').click();
  await panel.getByRole("button", { name: "Actions for Cargo.toml" }).click();
  await page.getByRole("menuitem", { name: "Open in tab", exact: true }).click();
  await expect(panel.getByRole("region", { name: "Read Cargo.toml" })).toContainText("Mock file contents");
});

test("Edit in Code opens the file with line numbers, cursor and clean state", async ({ page }) => {
  await editInCode(page);
  await expect(code(page)).toContainText("// Cargo.toml");
  await expect(workspace(page).locator(".cm-lineNumbers")).toContainText("1");
  await expect(workspace(page).getByRole("button", { name: "Ln 1, Col 1" })).toBeVisible();
  await expect(unsaved(page)).toHaveCount(0);
  await expect(save(page)).toBeDisabled();
});

test("typing marks the tab unsaved and successive saves use the new revision", async ({ page }) => {
  await editInCode(page);
  const saved = () => page.waitForResponse(response =>
    response.request().method() === "PUT" && new URL(response.url()).pathname.endsWith("/files/content"));
  await code(page).focus();
  await page.keyboard.press("End");
  await page.keyboard.type(" edited");
  await expect(unsaved(page)).toBeVisible();
  await expect(save(page)).toBeEnabled();
  const first = saved();
  await page.keyboard.press("ControlOrMeta+s");
  const response = await first;
  expect(response.ok()).toBe(true);
  const file = await response.json();
  expect(file.revision).toBeTruthy();
  expect(file.content).toContain(" edited");
  await expect(unsaved(page)).toHaveCount(0);
  await expect(save(page)).toBeDisabled();
  await expect(code(page)).toBeFocused();
  await page.keyboard.type("!");
  await expect(unsaved(page)).toBeVisible();
  const second = saved();
  await save(page).click();
  const next = await second;
  expect(next.ok()).toBe(true);
  expect(next.request().postDataJSON().base_revision).toBe(file.revision);
  expect((await next.json()).content).toContain(" edited!");
  await expect(unsaved(page)).toHaveCount(0);
  await expect(save(page)).toBeDisabled();
});

test("Find highlights both matches and Go to line moves the cursor", async ({ page }) => {
  await editInCode(page);
  await code(page).press("ControlOrMeta+f");
  const find = workspace(page).getByRole("textbox", { name: "Find", exact: true });
  await find.pressSequentially("//");
  await expect(code(page).locator(".cm-searchMatch")).toHaveCount(2);
  await find.press("Enter");
  await expect(code(page).locator(".cm-line").nth(0).locator(".cm-searchMatch-selected")).toHaveText("//");
  await find.press("Enter");
  await expect(code(page).locator(".cm-line").nth(1).locator(".cm-searchMatch-selected")).toHaveText("//");
  await find.press("Escape");
  await workspace(page).getByRole("button", { name: /^Ln 2, Col / }).click();
  const line = workspace(page).locator('.cm-goto-line input[name="line"]');
  await expect(line).toHaveValue("2");
  await line.fill("1");
  await line.press("Enter");
  await expect(workspace(page).getByRole("button", { name: "Ln 1, Col 1" })).toBeVisible();
});

test("closing an unsaved tab asks, Cancel keeps the draft and Discard closes it", async ({ page }) => {
  await editInCode(page);
  await code(page).focus();
  await page.keyboard.type("draft");
  const close = async () => {
    await tab(page).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Close", exact: true }).click();
  };
  await close();
  const dialog = page.getByRole("dialog", { name: "Save Cargo.toml before closing?" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(unsaved(page)).toBeVisible();
  await expect(code(page)).toContainText("draft");
  await close();
  await dialog.getByRole("button", { name: "Discard" }).click();
  await expect(tab(page)).toHaveCount(0);
  await expect(code(page)).toHaveCount(0);
});

test("the tab menu copies the path and offers the outside editor", async ({ page }) => {
  await openTabMenu(page);
  await expect(page.getByRole("menuitem", { name: "Copy path" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Copy relative path" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Open in External Editor" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Close tab" })).toBeVisible();
});
