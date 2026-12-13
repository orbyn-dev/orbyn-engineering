import { expect, test } from "@playwright/test";

for (const width of [375, 1280]) {
  test(`eng2-turn-skills: inspect the exact load and return to the same turn at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/invoice-skills?to=/%23/threads/t-done");
    const writes: { method: string; path: string; body: string | null }[] = [];
    page.on("request", (request) => {
      const { pathname: path, search } = new URL(request.url());
      if (request.method() !== "GET" && /^\/api\/(memory|skills|threads|crew)(\/|$)/.test(path)) {
        writes.push({ method: request.method(), path: path + search, body: request.postData() });
      }
    });
    const draft = "Unsent question about local date checks";
    const composer = page.getByRole("textbox", { name: /^Message/ });
    await composer.fill(draft);
    const log = page.getByRole("log", { name: "Thread messages" });
    const turn = (prompt: string) => log.locator(".item-message").filter({ hasText: prompt });
    await expect(turn("What does invoice-export cover?")).toBeVisible();
    await expect(turn("What does invoice-export cover?").locator(".turn-skills")).toHaveCount(0);
    await expect(log.locator(".turn-skills")).toHaveCount(2);
    const library = turn("Check the invoice dates").locator(".turn-skills");
    const device = turn("Compare the local checks.").locator(".turn-skills");
    await expect(library.locator("summary")).toHaveText("Skills loaded · 1");
    await expect(device.locator("summary")).toHaveText("Skills loaded · 2");
    await library.locator("summary").press("Enter");
    await expect(library.getByRole("listitem")).toHaveCount(1);
    await expect(library).toContainText("Library · a41c9e2c0ffe");
    await expect(library).not.toContainText("Device");
    await expect(library).not.toContainText("csv-review");
    const opener = library.getByRole("button", { name: "See invoice-export in Activity" });
    await expect(opener).toBeVisible();
    expect(await library.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
    await opener.press("Enter");
    const panel = page.getByRole("complementary", { name: "Thread context" });
    const receipt = panel.locator('[data-activity-seq="13"]');
    await expect(receipt.locator(".timeline-label")).toHaveText("Loaded · invoice-export");
    await expect(receipt.locator("details")).toHaveJSProperty("open", true);
    await expect(receipt.getByText("a41c9e2c0ffee0123456789abcdef0123456789a", { exact: true })).toBeVisible();
    await expect(receipt.getByText("7a".repeat(32), { exact: true })).toBeVisible();
    await expect(panel.locator("[data-activity-seq] details[open]")).toHaveCount(1);
    expect(await receipt.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
    await panel.getByRole("button", { name: width === 375 ? "Back to thread" : "Close side panel" }).press("Enter");
    await expect(panel).toBeHidden();
    await expect(library).toHaveJSProperty("open", true);
    await expect(opener).toBeInViewport();
    await expect(composer).toHaveValue(draft);
    await expect(page).toHaveURL(/#\/threads\/t-done$/);
    await device.locator("summary").press("Space");
    await expect(device.getByText("Device", { exact: true })).toHaveCount(2);
    await expect(device.getByRole("button", { name: "See csv-review in Activity" })).toBeVisible();
    // useVisit can mark this thread read while navigating the panel.
    for (const write of writes) {
      expect(write).toEqual({ method: "PATCH", path: "/api/threads/t-done", body: JSON.stringify({ visited: true }) });
    }
  });
}
