import { expect, test } from "@playwright/test";

test("eng2-quick-jump: narrow keyboard search distinguishes threads and opens the plan owner", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 780 });
  await page.goto("/__mock/scenario/invoice-jump?to=/%23/threads/t-tools");
  await expect(page.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible();
  const reads: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (path.includes("session-plan")) reads.push(path);
  });
  await page.keyboard.press("ControlOrMeta+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  const field = palette.getByRole("combobox", { name: "Search" });
  await field.fill("invoice");
  const dates = palette.getByRole("button", { name: /Check invoice dates orbyn-engineering-app · fix\/dates/ });
  const receipts = palette.getByRole("button", { name: /Check invoice dates marketing-site · fix\/receipts/ });
  const plan = palette.getByRole("button", { name: /Improve invoice exports Open session · orbyn-engineering-app · Check invoice dates 1\/3/ });
  await expect(plan).toBeVisible();
  await expect(dates).toHaveAttribute("data-active", "true");
  await expect(receipts).toBeVisible();
  expect(reads.filter((url) => url.endsWith("/session-plans"))).toEqual(["/api/projects/p-app/session-plans"]);
  expect(reads.some((url) => url.startsWith("/api/threads/t-done/"))).toBe(false);
  for (const element of [palette, palette.locator("#palette-list"), dates, receipts, plan]) {
    expect(await element.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  }
  await field.press("ArrowDown");
  await expect(receipts).toHaveAttribute("data-active", "true");
  await field.press("ArrowDown");
  await expect(plan).toHaveAttribute("data-active", "true");
  await expect(plan).toBeInViewport();
  await expect(field).toBeFocused();
  await field.press("Enter");
  await expect(palette).toBeHidden();
  await expect(page).toHaveURL(/#\/threads\/t-done$/);
  await expect(page.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+k");
  await field.fill("invoice dates");
  await expect(dates).toHaveAttribute("data-active", "true");
  await field.press("ArrowDown");
  await expect(receipts).toHaveAttribute("data-active", "true");
  await field.press("Enter");
  await expect(page).toHaveURL(/#\/threads\/t-empty$/);
});
