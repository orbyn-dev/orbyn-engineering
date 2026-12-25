import { expect, test, type Page } from "@playwright/test";
/** Pass 644 (#3976): inline project-record receipts replace the closed Activity records disclosures. */
const RECEIPTS = ["while-away", "continuity", "workspace", "always-on", "compare", "feature-health"] as const;
async function openActivity(page: Page, scenario = "crew-nextgen-receipts") {
  const to = encodeURIComponent("/#/crew/activity?project=p-app");
  await page.goto(`/__mock/scenario/${scenario}?to=${to}`, { waitUntil: "domcontentloaded" });
}
test("renders six inline receipts and opens each destination with Back to Activity", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await openActivity(page);
  const records = page.getByRole("region", { name: "Project records" });
  await expect(records).toBeVisible();
  await expect(records.locator("[data-record]")).toHaveCount(6);
  await expect(records.locator("details")).toHaveCount(0);
  for (const id of RECEIPTS) await expect(records.locator(`[data-record="${id}"]`)).toHaveAttribute("data-state", "ready");
  const copy: Array<[string, string]> = [
    ["while-away", "1 blocker · 1 challenged decision · 1 approval needed"], ["continuity", "Builder paused after a provider disconnect"],
    ["workspace", "1 workspace · 1 grant · browser control idle"], ["always-on", "1 open observation · 1 active runner"],
    ["compare", "No winner · Inconclusive"], ["feature-health", "1 at risk · 1 invalidated · 1 restored"],
  ];
  for (const [id, text] of copy) await expect(records.locator(`[data-record="${id}"]`)).toContainText(text);
  const destinations: Array<[string, string]> = [
    ["Review while you were away", "Return briefing"], ["Open Continuity detail", "Continuity"], ["Open workspace access detail", "Workspace access"],
    ["Open Always-On detail", "Always-On"], ["Open compare evidence detail", "Compare evidence"], ["Open feature health detail", "Feature health"],
  ];
  for (const [action, title] of destinations) {
    await page.getByRole("button", { name: action }).click();
    const destination = page.getByRole("region", { name: `${title} record` });
    await expect(destination).toBeVisible();
    await expect(destination.getByRole("heading", { name: title, exact: true })).toBeVisible();
    const back = destination.getByRole("button", { name: "Back to Activity" });
    await expect(back).toBeFocused();
    await back.click();
    await expect(records.getByRole("button", { name: action })).toBeFocused();
    await expect(page.getByRole("region", { name: "Project records" })).toBeVisible();
    await expect(page.getByRole("button", { name: "All", exact: true })).toHaveAttribute("aria-pressed", "true");
  }
});
test("keeps six receipts reachable at 420 px without sideways scroll", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 900 });
  await openActivity(page);
  const records = page.getByRole("region", { name: "Project records" });
  await expect(records).toBeVisible();
  await expect(page.getByRole("button", { name: "All", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Reviewer", exact: true })).toBeVisible();
  const boxes = await records.evaluate((node) => {
    const width = document.documentElement.clientWidth;
    return {
      sideways: document.documentElement.scrollWidth - width, width,
      rows: [...node.querySelectorAll("[data-record]")].map((row) => ({
        id: row.getAttribute("data-record"), left: row.getBoundingClientRect().left, right: row.getBoundingClientRect().right,
        actionsRight: row.querySelector(".cng-rec-acts")?.getBoundingClientRect().right ?? 0,
      })),
    };
  });
  expect(boxes.sideways, "the page scrolls sideways").toBeLessThanOrEqual(1);
  expect(boxes.rows.map((row) => row.id)).toEqual([...RECEIPTS]);
  for (const row of boxes.rows) {
    expect(row.left, `${row.id} starts inside the viewport`).toBeGreaterThanOrEqual(0);
    expect(row.right, `${row.id} ends inside the viewport`).toBeLessThanOrEqual(boxes.width + 1);
    expect(row.actionsRight, `${row.id} actions fit`).toBeLessThanOrEqual(boxes.width + 1);
  }
  const opener = records.getByRole("button", { name: "Open feature health detail" });
  await opener.focus();
  await page.keyboard.press("Enter");
  const back = page.getByRole("button", { name: "Back to Activity" });
  await expect(back).toBeFocused();
  await expect(back).toBeInViewport();
  await page.keyboard.press("Enter");
  await expect(opener).toBeFocused();
  await expect(opener).toBeInViewport();
});

test("returns keyboard focus to the visible Retry when a scrolled receipt fails to reload", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 440 });
  await openActivity(page);
  const receipt = page.locator('[data-record="feature-health"]');
  const opener = receipt.getByRole("button", { name: "Open feature health detail" });
  await opener.scrollIntoViewIfNeeded();
  await expect(page.getByRole("button", { name: "All", exact: true })).not.toBeInViewport();
  await opener.press("Enter");
  await expect(page.getByRole("button", { name: "Back to Activity" })).toBeFocused();
  await page.route("**/maintenance", (route) => route.fulfill({ status: 503 }));
  await page.keyboard.press("Enter");
  const retry = receipt.getByRole("button", { name: "Retry" });
  await expect(retry).toBeFocused();
  await expect(retry).toBeInViewport();
});
