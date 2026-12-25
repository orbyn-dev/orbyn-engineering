import { expect, test } from "@playwright/test";

for (const width of [1280, 1920]) {
  test(`provider table columns align at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/__mock/scenario/default", { waitUntil: "domcontentloaded" });
    await page.goto("/#/settings/providers", { waitUntil: "domcontentloaded" });
    const providers = page.getByRole("table", { name: "Providers", exact: true });
    await expect(providers.getByText("Ready", { exact: true }).first()).toBeVisible();
    await expect(providers.getByText("Sign in required", { exact: true }).first()).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    for (const name of ["Providers", "Other providers"]) {
      const table = page.getByRole("table", { name, exact: true });
      await expect(table).toBeVisible();
      await expect(table.getByRole("columnheader")).toHaveText([
        "Provider", "Runtime", "Readiness", "Account", "Default model", "In use",
      ]);
      await expect(table.getByRole("rowheader").first()).toBeVisible();
      const label = table.locator(".pw-pill .native-status-pill-label").first();
      await expect(label).toBeVisible();
      await label.evaluate((element) => { element.textContent = `Update ${"1234567890".repeat(5)}`; });
      const positions = await table.getByRole("row").evaluateAll((rows) => rows.map((row) =>
        Array.from(row.children, (cell) => {
          const { left, width, height } = cell.getBoundingClientRect();
          return { left, width, height, visibility: getComputedStyle(cell).visibility };
        }),
      ));
      const header = positions[0]!;
      for (const [index, row] of positions.entries()) {
        expect(row, `${name} row ${index}`).toHaveLength(6);
        for (const [column, cell] of row.entries()) {
          expect(cell.visibility).toBe("visible");
          expect(cell.width).toBeGreaterThan(0);
          expect(cell.height).toBeGreaterThan(0);
          expect(Math.abs(cell.left - header[column]!.left)).toBeLessThanOrEqual(1);
          expect(Math.abs(cell.width - header[column]!.width)).toBeLessThanOrEqual(1);
        }
      }
      const overflow = await table.locator("tbody td:nth-child(3), .pw-pill").evaluateAll((cells) =>
        cells.filter((cell) => cell.scrollWidth > cell.clientWidth + 1 || cell.scrollHeight > cell.clientHeight + 1)
          .map((cell) => cell.textContent),
      );
      expect(overflow, `${name} readiness clipping`).toEqual([]);
    }
  });
}
