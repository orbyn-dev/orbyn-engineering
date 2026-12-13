import { expect, test } from "@playwright/test";

for (const width of [375, 1160]) {
  test(`eng2-plan-dependencies: protects prerequisite order at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 780 });
    await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
    if (width === 375) {
      await page.getByRole("button", { name: "Thread menu", exact: true }).click();
      await page.getByRole("menuitem", { name: "Session", exact: true }).click();
    } else await page.getByRole("button", { name: "Session", exact: true }).click();
    await page.getByRole("button", { name: "Revise plan", exact: true }).click();
    const editor = page.getByRole("dialog", { name: "Revise plan", exact: true });
    const toggle = (step: number) => editor.getByRole("button", { name: `Prerequisites for step ${step}`, exact: true });
    const complete = (step: number) => editor.getByLabel(`Complete step ${step}`, { exact: true });
    await toggle(3).click();
    const dates = editor.getByRole("checkbox", { name: "Resolve two failed date edits", exact: true });
    await dates.focus();
    await dates.press("Space");
    await expect(complete(3)).toBeDisabled();
    await expect(editor.getByRole("button", { name: "Remove step 2" })).toBeDisabled();
    await toggle(2).click();
    await expect(editor.getByRole("checkbox", { name: "Verify the download" })).toBeDisabled();
    await expect(editor.getByText("This would create a cycle.")).toBeVisible();
    expect(await editor.locator(".dialog-body").evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await editor.getByRole("button", { name: "Save revision" }).click();
    await expect(page.getByText("Revision 3 saved")).toBeVisible();
    await expect(page.getByText("Waiting for Resolve two failed date edits", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "Revise plan", exact: true }).click();
    await expect(complete(3)).toBeDisabled();
    await complete(2).check();
    await complete(3).check();
    await expect(complete(2)).toBeDisabled();
    await complete(3).uncheck();
    await toggle(3).click();
    await dates.uncheck();
    await expect(editor.getByRole("button", { name: "Remove step 2" })).toBeEnabled();
    await editor.getByRole("button", { name: "Save revision" }).click();
    await expect(page.getByText("Revision 4 saved")).toBeVisible();
    await page.getByRole("button", { name: "Revise plan", exact: true }).click();
    await toggle(3).click();
    await expect(dates).not.toBeChecked();
  });
}
