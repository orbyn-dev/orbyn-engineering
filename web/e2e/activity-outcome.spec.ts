import { expect, test } from "@playwright/test";

for (const width of [375, 1440]) {
  test(`eng2-activity-outcome: review 534 calls without losing place at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 });
    await page.goto("/__mock/scenario/invoice-outcome?to=/%23/threads/t-done");
    await page.getByRole("button", { name: "Show side panel", exact: true }).press("Enter");
    await page.getByRole("button", { name: "Open a tab" }).press("Enter");
    await page.getByRole("menuitem", { name: /^Activity/ }).click();
    const view = page.locator(".activity-view");
    const button = (name: string) => view.getByRole("button", { name, exact: true });
    await expect(view.getByText("Latest run · Finished")).toBeVisible();
    await expect(view.getByText("534", { exact: true })).toBeVisible();
    await expect(view.getByText("4h 31m", { exact: true })).toBeVisible();
    const reads = button("Read · invoices.csv × 3");
    await reads.press("Enter");
    const evidence = view.locator(".activity-group summary");
    await expect(evidence).toHaveCount(3);
    await evidence.first().press("Enter");
    await expect(view.getByRole("region", { name: "Call evidence" })).toBeVisible();
    await evidence.first().press("Escape");
    await expect(evidence.first()).toBeFocused();
    await button("Review failures").click();
    await expect(button("Back to overview")).toBeFocused();
    await expect(view.locator(".timeline [data-activity-seq]")).toHaveCount(2);
    await expect(view.locator(".timeline time").first()).toHaveAttribute("datetime", "2026-12-13T13:29:00.000Z");
    await view.getByText("Show details", { exact: true }).first().click();
    await expect(view.getByText(/The export changed after the file was read/)).toBeVisible();
    expect(await view.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await button("Back to overview").press("Enter");
    await expect(button("Review failures")).toBeFocused();
    await expect(reads).toHaveAttribute("aria-expanded", "true");
    await button("All events").click();
    await expect(reads).toHaveCount(0);
    await expect(view.getByText("Read invoices.csv", { exact: true })).toHaveCount(3);
  });
}
