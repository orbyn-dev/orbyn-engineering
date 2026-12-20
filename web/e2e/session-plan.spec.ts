import { expect, test } from "@playwright/test";

test("eng2-plan-active: a saved checklist survives reopening across narrow and desktop layouts", async ({ page }) => {
  await page.setViewportSize({ width: 1160, height: 780 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  const dialog = page.getByRole("dialog");
  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  await expect(dialog).toHaveAccessibleName("Explain how the event log resumes");
  await dialog.getByRole("button", { name: "Attach plan" }).click();
  await dialog.getByLabel("Title", { exact: true }).fill("Improve invoice exports");
  await dialog.getByLabel("Constraints").fill("Keep the current CSV column order.");
  await dialog.getByRole("button", { name: "Add step" }).click();
  await dialog.getByRole("textbox", { name: "Step 1" }).fill("Verify the download");
  await dialog.getByRole("button", { name: "Use as session plan" }).click();
  await expect(dialog).toContainText("0 of 1 complete");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await page.reload();
  await page.setViewportSize({ width: 375, height: 780 });
  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  await expect(dialog).toHaveAccessibleName("Explain how the event log resumes");
  await expect(dialog).toContainText("Improve invoice exports");
  await dialog.getByRole("button", { name: "Revise plan" }).click();
  await dialog.getByRole("checkbox", { name: "Complete step 1" }).check();
  await dialog.getByRole("button", { name: "Save revision" }).click();
  await expect(dialog).toContainText("1 of 1 complete");
  await dialog.getByRole("button", { name: "Compare revisions" }).click();
  for (const width of [375, 1160]) {
    await page.setViewportSize({ width, height: 780 });
    await expect(dialog.getByLabel("From revision")).toBeVisible();
    expect(await dialog.locator(".dialog-body").evaluate((body) => body.scrollWidth - body.clientWidth)).toBe(0);
  }
  await dialog.getByRole("button", { name: "Back to plan" }).click();
  await dialog.getByRole("button", { name: "Detach plan" }).click();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toContainText("Current revision 2");
});

test("eng2-session-narrow: long unbroken Markdown and steps wrap at 375px", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 740 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toHaveAccessibleName("Explain how the event log resumes");
  await dialog.getByRole("button", { name: "Attach plan" }).click();
  await dialog.getByLabel("Local Markdown file").setInputFiles({
    name: "invoices.md", mimeType: "text/markdown", buffer: Buffer.from("# Export\n" + "x".repeat(4000)),
  });
  await dialog.getByRole("button", { name: "Use file in draft" }).click();
  await dialog.getByRole("button", { name: "Add step" }).click();
  await dialog.getByRole("textbox", { name: "Step 1" }).fill("s".repeat(295));
  await dialog.getByRole("button", { name: "Use as session plan" }).click();
  await dialog.getByText("Read plan", { exact: true }).click();
  await expect(dialog.getByText("First open step · " + "s".repeat(295), { exact: true })).toBeVisible();
  const details = dialog.getByLabel("Step details for " + "s".repeat(295), { exact: true });
  await details.focus();
  await expect(details).toBeFocused();
  await details.press("Space");
  await expect(dialog.getByText("Prerequisites", { exact: true })).toBeVisible();
  await expect(dialog.getByText("Dependent steps", { exact: true })).toBeVisible();
  expect(await dialog.locator(".dialog-body").evaluate((body) => body.scrollWidth - body.clientWidth)).toBe(0);
});
