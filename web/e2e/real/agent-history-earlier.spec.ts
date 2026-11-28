import { expect, test } from "@playwright/test";
import { mkdirSync, realpathSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * K36: an imported Claude session's earlier messages, in a real browser against the real service. The session is a synthetic
 * history file in the service's own CLAUDE_CONFIG_DIR (never a real engine's), imported through the real import route; the page
 * draws the last page above the line that says where it came from, Show earlier reads the next pages through the real cursor,
 * and a session file that has moved gives the real `history_unreadable` answer and the banner with Try again.
 * A Codex history (a synthetic rollout file in the service's own CODEX_HOME) is read the same way in the second case.
 * Not reached: a real Claude or Codex resume of an imported session (needs a sign-in).
 */

let service: Service;
let projectId = "";
const SESSION = "5b0c1f4e-2d36-4a8b-9c71-0e5a3b7d4f10";
const COUNT = 120;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject());
});
test.afterAll(() => service.stop());

test("Show earlier reads the imported session's pages, and a moved file shows the banner with Try again", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1280, height: 792 });
  const folder = join(dirname(service.dataDir), "claude", "projects", "synthetic");
  mkdirSync(folder, { recursive: true });
  const file = join(folder, `${SESSION}.jsonl`);
  const lines = Array.from({ length: COUNT }, (_, i) => {
    const role = i % 2 === 0 ? "user" : "assistant";
    return JSON.stringify({ type: role, uuid: crypto.randomUUID(), sessionId: SESSION, cwd: service.repo, message: { role, content: `earlier message ${i}` } });
  });
  writeFileSync(file, `${lines.join("\n")}\n`);

  const imported = await service.api<{ thread_id: string; imported: boolean }>("POST", "/api/history/import", { engine: "claude", session_id: SESSION });
  expect(imported.imported).toBe(true);

  await page.goto(`${service.page}#/threads/${imported.thread_id}`);
  const earlier = page.getByRole("region", { name: "Earlier messages" });
  await expect(earlier).toBeVisible({ timeout: 30_000 });
  await expect(earlier.getByText(`Claude Code · ${COUNT} earlier messages`)).toBeVisible();
  await expect(earlier.getByTestId("earlier-message")).toHaveCount(50);
  await expect(earlier.getByTestId("earlier-message").last()).toHaveText(`earlier message ${COUNT - 1}`);
  await expect(earlier.getByText(/Imported .* · continues in Orbyn/)).toBeVisible();

  await earlier.getByRole("button", { name: "Show earlier" }).click();
  await expect(earlier.getByTestId("earlier-message")).toHaveCount(100);
  await earlier.getByRole("button", { name: "Show earlier" }).click();
  await expect(earlier.getByTestId("earlier-message")).toHaveCount(COUNT);
  await expect(earlier.getByTestId("earlier-message").first()).toHaveText("earlier message 0");
  await expect(earlier.getByRole("button", { name: "Show earlier" })).toHaveCount(0);

  // The file moves away: a reload reads it again and the real answer is the banner, never an empty section.
  renameSync(file, `${file}.away`);
  await page.reload();
  const banner = page.getByRole("status").filter({ hasText: "The earlier messages couldn’t be read." });
  await expect(banner).toBeVisible({ timeout: 30_000 });
  renameSync(`${file}.away`, file);
  await banner.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByRole("region", { name: "Earlier messages" })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("status").filter({ hasText: "couldn’t be read" })).toHaveCount(0);
  void projectId;
});

test("a Codex session imported from its rollout file shows its earlier messages in the page", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1280, height: 792 });
  const sid = "7c2e9a10-4b5d-4f6a-8d3c-1a2b3c4d5e6f";
  const folder = join(dirname(service.dataDir), "codex", "sessions", "2026", "11", "29");
  mkdirSync(folder, { recursive: true });
  const rows: unknown[] = [{ type: "session_meta", payload: { id: sid, cwd: realpathSync(service.repo) } }];
  for (let i = 0; i < 60; i++) {
    if (i % 3 === 2) rows.push({ type: "response_item", payload: { type: "function_call", name: "shell", arguments: "{}" } });
    else if (i % 3 === 0) rows.push({ type: "event_msg", payload: { type: "user_message", message: `codex question ${i}` } });
    else rows.push({ type: "event_msg", payload: { type: "agent_message", message: `codex answer ${i}` } });
  }
  writeFileSync(join(folder, `rollout-2026-11-29T00-00-00-${sid}.jsonl`), `${rows.map((row) => JSON.stringify(row)).join("\n")}\n`);

  const imported = await service.api<{ thread_id: string; imported: boolean }>("POST", "/api/history/import", { engine: "codex", session_id: sid });
  expect(imported.imported).toBe(true);
  await page.goto(`${service.page}#/threads/${imported.thread_id}`);
  const earlier = page.getByRole("region", { name: "Earlier messages" });
  await expect(earlier).toBeVisible({ timeout: 30_000 });
  await expect(earlier.getByText("Codex · 60 earlier messages")).toBeVisible();
  await expect(earlier.getByTestId("earlier-message")).toHaveCount(50);
  await expect(earlier.getByTestId("earlier-message").filter({ hasText: "Ran a command" }).first()).toBeVisible();
  await earlier.getByRole("button", { name: "Show earlier" }).click();
  await expect(earlier.getByTestId("earlier-message")).toHaveCount(60);
  await expect(earlier.getByRole("button", { name: "Show earlier" })).toHaveCount(0);
  await expect(earlier.getByTestId("earlier-message").first()).toHaveText("codex question 0");
});
