import { expect, test } from "@playwright/test";

test("resume the first unread file, then return to the same PR queue", async ({ page }) => {
  await page.goto("/__mock/scenario/pulls-resume");
  await page.goto("/#/pulls");
  await page.getByRole("button", { name: "Review requested", exact: true }).click();
  const row = page.locator(".pull-open").filter({ hasText: "Return to the page people came from" });
  await row.press("Enter");
  await page.getByRole("tab", { name: /^Files changed/ }).click();
  await page.getByRole("button", { name: "Continue review" }).press("Enter");
  await expect(page.locator(".pull-files summary").filter({ hasText: "auth/redirect.test.ts" })).toBeFocused();
  await expect(page.getByRole("checkbox", { name: "Viewed auth/redirect.test.ts" })).not.toBeChecked();
  await page.goBack();
  await expect(row).toBeFocused();
  await expect(page.getByRole("button", { name: "Review requested", exact: true })).toHaveAttribute("aria-pressed", "true");
});

test("review linked work and cancel an editable investigation without sending it", async ({ page }) => {
  await page.goto("/__mock/scenario/issue-triage");
  await page.goto("/#/issues");
  const issue = page.getByRole("button", { name: "Login sends people back to /home" });
  await expect(page.getByRole("link", { name: "Open thread" })).toHaveAttribute("href", "#/threads/t-done");
  await issue.press("Enter");
  await page.getByRole("button", { name: "Start a thread", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("link", { name: "Open thread" })).toBeVisible();
  await dialog.getByRole("checkbox", { name: "Investigation brief" }).check();
  const message = dialog.getByLabel("First message");
  await expect(message).toHaveValue(/How to verify the fix/);
  await expect(message).not.toHaveValue(/After sign-in/);
  await message.fill("Reproduce on a fresh project");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.goBack();
  await expect(issue).toBeFocused();
});
