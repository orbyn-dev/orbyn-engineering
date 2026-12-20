import { expect, test } from "@playwright/test";

for (const width of [320, 390, 1440]) {
  test(`transcript import keeps the destination visible at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 660 });
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    if (width < 800) await page.getByRole("button", { name: "Show sidebar" }).click();
    const project = "orbyn-engineering-app";
    const row = page.locator(".sidebar-scroll .folder-head").filter({ hasText: project }).first();
    await expect(row).toBeVisible();
    const point = await row.evaluate((element) => {
      const box = element.getBoundingClientRect();
      const clientX = Math.floor(box.right) - 12;
      const clientY = Math.floor(box.top + box.height / 2);
      const dataTransfer = new DataTransfer();
      dataTransfer.items.add(new File(["{}"], "Redirect loop on logout.orbyn.json", { type: "application/json" }));
      for (const type of ["dragenter", "dragover"]) {
        element.dispatchEvent(new DragEvent(type, { dataTransfer, clientX, clientY, bubbles: true, cancelable: true }));
      }
      return { clientX, clientY };
    });
    const hint = page.locator(".transcript-drop-hint");
    await expect(hint).toContainText(`Drop to import into ${project}`);
    const box = await hint.boundingBox();
    expect(box!.x).toBeGreaterThanOrEqual(8);
    expect(box!.x + box!.width).toBeLessThanOrEqual(width - 8);
    expect(box!.y).toBe(point.clientY + 16);
    if (width === 1440) expect(box!.x).toBe(point.clientX + 16);
    // Resizing during the drag must reposition the existing hint without another pointer event.
    await page.setViewportSize({ width, height: point.clientY + 48 });
    const moved = await hint.boundingBox();
    expect(moved!.y).toBeGreaterThanOrEqual(8);
    expect(moved!.y + moved!.height).toBeLessThanOrEqual(point.clientY + 40);
    await row.dispatchEvent("dragleave");
    await expect(hint).toHaveCount(0);
  });
}

