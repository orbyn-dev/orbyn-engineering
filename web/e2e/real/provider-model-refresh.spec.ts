import { expect, test } from "@playwright/test";
import { mkdtempSync, rmSync, writeFileSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { startProject, type Service } from "./service";

let root = "";
let service: Service;
test.beforeAll(async () => {
  root = mkdtempSync(join(tmpdir(), "orbyn-model-refresh-"));
  writeFileSync(join(root, "lost-models"), "");
  ({ service } = await startProject({ fakeEngines: true, engineLaunchLog: join(root, "launches") }));
});
test.afterAll(async () => {
  try {
    await service?.stop();
  } finally {
    if (root) rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

// Protocol doubles exercise service cache orchestration, not provider qualification.
test("model refresh retains the real service's good list after discovery failure and recovers", async ({ page }, info) => {
  await page.goto(`${service.page}#/settings/providers`);
  await page.getByRole("table", { name: "Providers" }).getByRole("button", { name: "Open Codex", exact: true }).click();
  await page.getByRole("tab", { name: "Models", exact: true }).click();
  const row = page.getByRole("tabpanel", { name: "Models", exact: true });
  // The empty-list callout also has a refresh button. Use the persistent panel action.
  const refresh = row.locator(".pw-row-actions").getByRole("button", { name: "Refresh models", exact: true });
  const warning = row.getByRole("alert").filter({ hasText: "Couldn’t refresh models." });
  const big = row.getByRole("table", { name: /^Models for / }).getByText("Fake Big", { exact: true });
  await expect(warning).toContainText("Try refreshing again.");
  unlinkSync(join(root, "lost-models"));
  await refresh.click();
  await expect(big).toBeVisible();
  writeFileSync(join(root, "lost-models"), "");
  const failed = page.waitForResponse((response) => response.url().includes("/api/engines/codex/models?refresh=true"));
  await refresh.click();
  const reply = await (await failed).json();
  expect(reply.error).toBeTruthy();
  expect(reply.models.some((model: { id: string }) => model.id === "fake-big")).toBe(true);
  await expect(warning).toContainText("Showing the last available list.");
  await expect(big).toBeVisible();
  await expect(refresh).toBeEnabled();
  await page.screenshot({ path: info.outputPath("model-refresh-failure.png") });
  unlinkSync(join(root, "lost-models"));
  await refresh.click();
  await expect(refresh).toBeEnabled();
  await expect(warning).toHaveCount(0);
  await expect(big).toBeVisible();
  await page.screenshot({ path: info.outputPath("model-refresh-recovered.png") });
});
