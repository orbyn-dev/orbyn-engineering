import { text } from "node:stream/consumers";
import { expect, test } from "@playwright/test";

for (const width of [375, 1280]) {
  test(`eng2-run-decisions: inspect one gate and edit the drawing by keyboard at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    const calls: string[] = [];
    page.on("request", (request) => {
      const { pathname, search } = new URL(request.url());
      if (/^\/api\/crew\/flow\/tasks\//.test(pathname) ||
          (pathname.startsWith("/api/crew/") && request.method() !== "GET")) {
        calls.push(request.method() + " " + pathname + search);
      }
    });
    await page.goto("/__mock/scenario/crew-decisions?to=/%23/crew/activity?project=p-app");
    const row = page.getByRole("list", { name: "Crew activity" }).getByRole("listitem").filter({ hasText: "Check invoice dates" });
    const opener = row.getByRole("button", { name: "Diagram this run" });
    await expect(opener).toBeVisible();
    expect(calls).toEqual([]);
    await opener.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Run diagram" });
    const sequence = dialog.getByRole("region", { name: "Decision sequence" });
    await expect(sequence).toContainText("2026-11-07 13:25:00 UTC");
    await expect(sequence).toContainText("Same time · order unknown");
    await expect(sequence).toContainText("Time unknown");
    const trigger = dialog.getByRole("button", { name: "Show evidence for decision 1", exact: true });
    await trigger.press("Enter");
    const evidence = dialog.getByRole("region", { name: "Decision evidence" });
    await expect(evidence).toContainText("Checks");
    await expect(evidence).not.toContainText("Correctness");
    await dialog.getByRole("button", { name: "Back to diagram" }).press("Enter");
    await expect(trigger).toBeFocused();
    await dialog.getByText("Edit labels", { exact: true }).press("Space");
    const label = dialog.getByLabel("Decision 1 label", { exact: true });
    await expect(label).toHaveValue("Checks");
    await label.fill("Invoice checks");
    await dialog.getByRole("button", { name: "Regenerate" }).press("Enter");
    await expect(label).toHaveValue("Invoice checks");
    await expect(sequence).toContainText("Invoice checks");
    await dialog.getByText("Mermaid source", { exact: true }).press("Enter");
    await expect(dialog.locator("pre")).toContainText("Invoice checks");
    for (const box of [dialog, dialog.locator(".dialog-body"), sequence]) {
      expect(await box.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
    }
    const downloading = page.waitForEvent("download");
    await dialog.getByRole("button", { name: "Export SVG" }).press("Enter");
    const file = await downloading;
    try {
      expect(file.suggestedFilename()).toBe("crew-decisions.svg");
      const svg = await text(await file.createReadStream());
      const parsed = await page.evaluate((source) => {
        const doc = new DOMParser().parseFromString(source, "image/svg+xml");
        const unsafe = Array.from(doc.querySelectorAll("*")).filter((node) =>
          !["svg", "rect", "text", "title", "path"].includes(node.localName) ||
          node.getAttributeNames().some((name) => /^on|href|style/i.test(name)));
        return { root: doc.documentElement.localName, unsafe: unsafe.length, labels: doc.documentElement.textContent };
      }, svg);
      expect(parsed.root).toBe("svg");
      expect(parsed.unsafe).toBe(0);
      expect(parsed.labels).toContain("Invoice checks");
      expect(parsed.labels).toContain("Same time · order unknown");
      expect(parsed.labels).toContain("Time unknown");
      expect(svg).not.toMatch(/https:|javascript:|data:|url\(|<foreignObject|<script/i);
    } finally {
      await file.delete();
    }
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(opener).toBeFocused();
    expect(calls).toEqual(["GET /api/crew/flow/tasks/task-invoice/gates"]);
  });
}
