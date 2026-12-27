import { expect, test } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { startService, type Service } from "./service";

/**
 * K35/K36: finding and importing agent history from Settings > Threads in a real browser against the real service. A synthetic
 * Claude history in the service's own CLAUDE_CONFIG_DIR (never a real engine's) names a folder that is not a project yet:
 * the row offers Add folder, then Trust folder, then Import, which opens the thread. Not reached: a real Claude or Codex resume of the
 * imported session, Codex history, the Welcome steps with a real engine.
 */

let service: Service;
const SESSION = "7d1e9a52-4c88-4b0e-a3f6-91c2b5d8e043";
const PROMPT = "Fix the login redirect bug";

test.beforeAll(async () => {
  service = await startService();
});
test.afterAll(() => service.stop());

test("a saved Claude conversation goes from found to added, trusted, and imported", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1280, height: 792 });
  const folder = join(dirname(service.dataDir), "claude", "projects", "synthetic");
  mkdirSync(folder, { recursive: true });
  writeFileSync(
    join(folder, `${SESSION}.jsonl`),
    `${JSON.stringify({ type: "user", uuid: crypto.randomUUID(), sessionId: SESSION, cwd: service.repo, message: { role: "user", content: PROMPT } })}\n${JSON.stringify({ type: "assistant", uuid: crypto.randomUUID(), sessionId: SESSION, cwd: service.repo, message: { role: "assistant", content: "Looking at it." } })}\n`,
  );

  await page.goto(`${service.page}#/settings/chat`);
  await page.getByRole("button", { name: "Advanced" }).click();
  await page.getByRole("button", { name: "Import…" }).click();
  const row = page.getByText(PROMPT, { exact: true });
  await expect(row).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText(new RegExp(`Claude · ${service.repo.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`))).toBeVisible();

  // The folder is not a project yet: Add folder adds it, and it still waits for trust.
  await page.getByRole("button", { name: "Add folder" }).click();
  await expect(page.getByRole("button", { name: "Trust folder" })).toBeVisible({ timeout: 30_000 });
  const projects = await service.api<{ id: string; path: string }[]>("GET", "/api/projects");
  const project = projects.find((one) => one.path === service.repo);
  expect(project).toBeTruthy();
  await service.api("POST", `/api/projects/${project?.id}/trust`);

  await page.getByRole("button", { name: "Scan again" }).click();
  await page.getByRole("button", { name: `Import ${PROMPT}`, exact: true }).click();
  // Import opens the new thread itself.
  await expect(page).toHaveURL(/#\/threads\//, { timeout: 30_000 });
  const earlier = page.getByRole("region", { name: "Earlier messages" });
  await expect(earlier).toBeVisible({ timeout: 30_000 });
  await expect(earlier.getByTestId("earlier-message")).toHaveCount(2);
});
