import { expect, test } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());

test("a watched command that ends opens its capped output at the first line, not where it was following", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 800 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:long-live]");
  await expect(page).toHaveURL(/#\/threads\//);
  // The running call is one row; open it and watch the output follow its end.
  await page.locator("button.tcr").first().click();
  const tail = page.locator(".co.tail");
  await expect(tail).toBeVisible();
  await expect.poll(() => tail.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
  // The call ends while the turn is still open, so the same row now holds a capped block.
  const capped = page.locator(".co.cap");
  await expect(capped).toBeVisible({ timeout: 30_000 });
  await expect.poll(() => capped.evaluate((element) => element.scrollTop)).toBe(0);
  await expect(capped).toContainText("line 1");
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await settled(service, threadIdOf(page));
});

test("Pass 504 tc-phone-sheet: below 600 px tapping a tool-call row opens a bottom sheet with Copy, Close, and no horizontal overflow", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-rows]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));

  const fold = page.locator("button.work-summary").first();
  await expect(fold).toBeVisible();
  await fold.click();

  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 4 commands · 1 failed/ });
  await expect(group).toBeVisible();
  await group.click();

  const lint = page.getByRole("button", { name: "npm run lint Failed · exit code 1" });
  await expect(lint).toBeVisible();
  await lint.click();

  const sheet = page.getByRole("dialog");
  await expect(sheet).toBeVisible();
  await expect(sheet).toHaveAttribute("aria-modal", "true");
  await expect(sheet.locator(".pulls-grab")).toBeVisible();
  await expect(sheet.getByRole("button", { name: "Copy", exact: true })).toBeVisible();
  await expect(sheet.getByRole("button", { name: "Close" })).toBeVisible();
  await expect(sheet).toContainText("2 problems (1 error)");

  // No horizontal page or sheet overflow at 390px viewport.
  const overflow = await page.evaluate(() => {
    const dialog = document.querySelector<HTMLElement>("[role='dialog']");
    return {
      docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      sheetOverflow: dialog ? dialog.scrollWidth > dialog.clientWidth : true,
    };
  });
  expect(overflow).toEqual({ docOverflow: false, sheetOverflow: false });

  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(lint).toBeFocused();
});
