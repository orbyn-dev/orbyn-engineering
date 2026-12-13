import { expect, test, type Page } from "@playwright/test";

const panel = (page: Page) => page.getByRole("complementary", { name: "Thread context" });

async function openTool(page: Page, tool: string) {
  await panel(page).getByRole("button", { name: "Open a tab" }).click();
  await page.getByRole("menu", { name: "Open a tab" }).getByRole("menuitem", { name: new RegExp(`^${tool}`) }).click();
  await expect(panel(page).getByRole("tablist", { name: "Panel tabs" }).getByRole("tab", { name: tool })).toHaveAttribute("aria-selected", "true");
}

test("panel-workflow: review, edit, check Terminal and Browser, then recover the diff and unsaved file", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true })));
  const patch = ["@@ -0,0 +1,120 @@", ...Array.from({ length: 120 }, (_, index) => `+line ${index + 1}`), ""].join("\n");
  await page.route(/\/api\/threads\/t-done\/diff(?:\?|$)/, (route) => route.fulfill({
    json: ["src/first.ts", "src/second.ts"].map((path) => ({ path, patch, status: "added", additions: 120, deletions: 0 })),
  }));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await openTool(page, "Changes");
  const changed = panel(page).getByRole("button", { name: /^Added src\/second\.ts/ });
  await changed.click();
  const main = panel(page).locator(".x2main");
  await main.evaluate((element) => { element.scrollTop = 300; });
  await expect.poll(() => main.evaluate((element) => element.scrollTop)).toBe(300);
  const actions = panel(page).getByRole("button", { name: "Actions for src/second.ts" });
  await actions.click();
  await expect.poll(() => main.evaluate((element) => element.scrollTop)).toBe(300);
  await page.getByRole("menuitem", { name: "Open in tab" }).click();
  const editor = panel(page).getByRole("textbox", { name: "Edit src/second.ts" });
  await editor.fill("unsaved draft");
  await expect(panel(page).getByRole("tab", { name: "second.ts, unsaved changes" })).toBeVisible();
  await openTool(page, "Terminal");
  await expect(panel(page).locator(".terminal-drawer-body")).toBeVisible();
  await openTool(page, "Browser");
  await expect(panel(page).getByRole("textbox", { name: "Search or enter URL" })).toBeVisible();
  await openTool(page, "Changes");
  await expect(changed).toHaveAttribute("aria-current", "true");
  await expect.poll(() => main.evaluate((element) => element.scrollTop)).toBe(300);
  const more = panel(page).getByRole("button", { name: "More tabs" });
  await expect(more).toHaveAccessibleDescription(/attention needed/);
  await more.press("Enter");
  const file = page.getByRole("menuitem", { name: "second.ts, unsaved changes" });
  await expect(file).toContainText("Unsaved");
  await file.press("Enter");
  await expect(editor).toHaveValue("unsaved draft");
  const tab = panel(page).getByRole("tab", { name: "second.ts, unsaved changes" });
  await tab.press("Delete");
  const dialog = page.getByRole("dialog", { name: "Save changes to second.ts?" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(editor).toHaveValue("unsaved draft");
});
