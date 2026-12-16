import { expect, test } from "@playwright/test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Thread } from "../../src/api/types";
import { libraryReady, startService, type Service } from "./service";

/**
 * Welcome history-import session picker against the real `orbynd` service and a real browser (#2828 / #2819).
 * Seeds 4 synthetic sessions across 2 engines (Claude in CLAUDE_CONFIG_DIR, Pi in PI_CODING_AGENT_DIR) and
 * 2 projects with distinct timestamps, walks the Welcome wizard through adding and trusting the projects,
 * verifies the SessionPickTable columns, newest-first order, default 3 chosen, zero-chosen disabled state,
 * subset selection, and confirms via GET /api/threads that only the 2 chosen sessions are imported.
 */

const WINDOW = { width: 1280, height: 792 };

let service: Service | undefined;
let piDir: string | undefined;

interface SeedSession {
  engine: "claude" | "pi";
  id: string;
  title: string;
  cwd: string;
  projectName: string;
  updatedAt: string;
}

function writeClaudeSession(claudeRoot: string, session: SeedSession): void {
  const folder = join(claudeRoot, "projects", session.projectName);
  mkdirSync(folder, { recursive: true });
  const file = join(folder, `${session.id}.jsonl`);
  writeFileSync(
    file,
    [
      JSON.stringify({
        type: "user",
        uuid: crypto.randomUUID(),
        sessionId: session.id,
        cwd: session.cwd,
        message: { role: "user", content: session.title },
      }),
      JSON.stringify({
        type: "assistant",
        uuid: crypto.randomUUID(),
        sessionId: session.id,
        cwd: session.cwd,
        message: { role: "assistant", content: "Working on it." },
      }),
    ].join("\n") + "\n",
  );
  const stamp = new Date(session.updatedAt);
  utimesSync(file, stamp, stamp);
}

function writePiSession(piRoot: string, session: SeedSession): void {
  const slug = `--${session.cwd.replace(/^\/+/, "").replace(/[/\\:]/g, "-")}--`;
  const folder = join(piRoot, "sessions", slug);
  mkdirSync(folder, { recursive: true });
  const fileStamp = session.updatedAt.replace(/:/g, "-").replace(/\.000Z$/, "-000Z");
  const file = join(folder, `${fileStamp}_${session.id}.jsonl`);
  writeFileSync(
    file,
    [
      JSON.stringify({
        type: "session",
        version: 3,
        id: session.id,
        timestamp: session.updatedAt,
        cwd: session.cwd,
      }),
      JSON.stringify({
        type: "message",
        id: "u0",
        parentId: null,
        timestamp: session.updatedAt,
        message: { role: "user", content: [{ type: "text", text: session.title }] },
      }),
      JSON.stringify({
        type: "message",
        id: "a0",
        parentId: "u0",
        timestamp: session.updatedAt,
        message: { role: "assistant", content: [{ type: "text", text: "Done." }] },
      }),
    ].join("\n") + "\n",
  );
  const stamp = new Date(session.updatedAt);
  utimesSync(file, stamp, stamp);
}

test.beforeAll(async () => {
  piDir = mkdtempSync(join(tmpdir(), "orbyn-welcome-history-pi-"));
  service = await startService({ env: { PI_CODING_AGENT_DIR: piDir } });
  await libraryReady(service);
});

test.afterAll(async () => {
  if (service) await service.stop();
  if (piDir) rmSync(piDir, { recursive: true, force: true });
});

test("Welcome history picker lists 4 sessions newest-first, defaults to 3, and imports only the chosen subset", async ({ page }) => {
  test.setTimeout(120_000);
  if (!service || !piDir) throw new Error("Fixture service did not start.");
  const activeService = service;

  await page.setViewportSize(WINDOW);

  const repoPath = realpathSync(activeService.repo);
  const folderPath = realpathSync(activeService.folder);

  // Ordered newest to oldest so the first 3 start checked and the 4th starts unchecked.
  const seeded: SeedSession[] = [
    {
      engine: "claude",
      id: "11111111-1111-4111-8111-111111111111",
      title: "Audit token rotation",
      cwd: repoPath,
      projectName: "my-repo",
      updatedAt: "2026-12-04T12:00:00.000Z",
    },
    {
      engine: "pi",
      id: "22222222-2222-7222-8222-222222222222",
      title: "Refactor queue worker",
      cwd: folderPath,
      projectName: "my-folder",
      updatedAt: "2026-12-03T12:00:00.000Z",
    },
    {
      engine: "claude",
      id: "33333333-3333-4333-8333-333333333333",
      title: "Fix cache invalidation",
      cwd: repoPath,
      projectName: "my-repo",
      updatedAt: "2026-12-02T12:00:00.000Z",
    },
    {
      engine: "pi",
      id: "44444444-4444-7444-8444-444444444444",
      title: "Trim stale fixtures",
      cwd: folderPath,
      projectName: "my-folder",
      updatedAt: "2026-12-01T12:00:00.000Z",
    },
  ];

  const claudeRoot = join(dirname(activeService.dataDir), "claude");
  for (const session of seeded) {
    if (session.engine === "claude") writeClaudeSession(claudeRoot, session);
    else writePiSession(piDir, session);
  }

  // Guided setup stays available from Welcome without blocking a fresh launch.
  await page.goto(activeService.page);
  await expect(page.getByRole("heading", { name: "Open a project" })).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => (location.hash = "#/welcome"));
  await page.getByRole("button", { name: "Guided setup" }).click();
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering" })).toBeVisible();
  await page.getByRole("button", { name: "Start" }).click();

  // Step 1: Connect an agent -> Continue.
  await expect(page.getByRole("heading", { name: "Connect an agent" })).toBeVisible();
  await page.getByRole("button", { name: "Continue" }).click();

  // Step 2: Add a project (add the first via the UI, add the second via API, and trust both so their history is importable).
  await expect(page.getByRole("heading", { name: "Add a project" })).toBeVisible();
  const folderField = page.getByLabel("Folder path");
  await folderField.fill(activeService.repo);
  await folderField.press("Enter");
  await expect(page.locator(".palette-group", { hasText: "Added" })).toBeVisible({ timeout: 30_000 });

  await activeService.api("POST", "/api/projects/add", { path: activeService.folder });
  const projects = await activeService.api<{ id: string; path: string }[]>("GET", "/api/projects");
  const repoProject = projects.find((project) => project.path === repoPath);
  const folderProject = projects.find((project) => project.path === folderPath);
  expect(repoProject).toBeTruthy();
  expect(folderProject).toBeTruthy();
  await activeService.api("POST", `/api/projects/${repoProject?.id}/trust`);
  await activeService.api("POST", `/api/projects/${folderProject?.id}/trust`);

  await page.getByRole("button", { name: "Continue" }).click();

  // Step 3: Choose how agents ask -> Continue into HistoryImportStep.
  await expect(page.getByRole("heading", { name: "Choose how agents ask" })).toBeVisible();
  await page.getByRole("button", { name: "Continue" }).click();

  await expect(page.getByRole("heading", { name: "Bring in your agent history" })).toBeVisible({ timeout: 30_000 });

  const table = page.getByRole("table", { name: "Sessions to import" });
  await expect(table).toBeVisible();
  await expect(table.getByRole("columnheader")).toHaveText(["", "Session", "Project", "Last used"]);

  const rows = table.getByRole("row");
  await expect(rows).toHaveCount(5);

  for (const [index, session] of seeded.entries()) {
    const row = rows.nth(index + 1);
    const checkbox = row.getByRole("checkbox", { name: `Import ${session.title}` });
    await expect(checkbox).toBeVisible();
    if (index < 3) await expect(checkbox).toBeChecked();
    else await expect(checkbox).not.toBeChecked();
    await expect(row.getByRole("cell").nth(1)).toHaveText(session.title);
    await expect(row.getByRole("cell").nth(2)).toHaveText(session.projectName);
    await expect(row.getByRole("cell").nth(3)).not.toBeEmpty();
  }

  await expect(page.getByRole("button", { name: "Import 3 sessions" })).toBeEnabled();
  await expect(page.getByText("Found 4 sessions in 2 projects. 3 chosen. You can import more later in Settings › Providers.")).toBeVisible();

  // Uncheck all 3 default-selected rows -> Import 0 sessions is disabled.
  for (const session of seeded.slice(0, 3)) {
    await page.getByRole("checkbox", { name: `Import ${session.title}` }).uncheck();
  }
  await expect(page.getByRole("button", { name: "Import 0 sessions" })).toBeDisabled();
  await expect(page.getByText("Found 4 sessions in 2 projects. 0 chosen. You can import more later in Settings › Providers.")).toBeVisible();

  // Re-check a chosen subset of 2 specific sessions (1 Claude in my-repo + 1 Pi in my-folder, including the oldest row).
  const [newest, , , oldest] = seeded;
  if (!newest || !oldest) throw new Error("Expected 4 seeded sessions.");
  const chosen = [newest, oldest];
  for (const session of chosen) {
    await page.getByRole("checkbox", { name: `Import ${session.title}` }).check();
  }
  const importButton = page.getByRole("button", { name: "Import 2 sessions" });
  await expect(importButton).toBeEnabled();
  await expect(page.getByText("Found 4 sessions in 2 projects. 2 chosen. You can import more later in Settings › Providers.")).toBeVisible();

  await importButton.click();

  await expect(page.getByRole("heading", { name: "Bringing in your agent history" })).toBeVisible();
  await expect(page.getByRole("progressbar", { name: "Import progress" })).toHaveAttribute("aria-valuenow", "100", { timeout: 30_000 });
  await expect(page.getByText("2 of 2")).toBeVisible();
  await expect(page.getByRole("button", { name: "Finish" })).toBeEnabled();

  await page.getByRole("button", { name: "Finish" }).click();

  const threads = await activeService.api<Thread[]>("GET", "/api/threads");
  expect(threads).toHaveLength(2);
  expect(threads.map((thread) => thread.title).sort()).toEqual(chosen.map((session) => session.title).sort());

  const byTitle = new Map(threads.map((thread) => [thread.title, thread]));
  expect(byTitle.get("Audit token rotation")?.engine).toBe("claude");
  expect(byTitle.get("Audit token rotation")?.project_id).toBe(repoProject?.id);
  expect(byTitle.get("Trim stale fixtures")?.engine).toBe("pi");
  expect(byTitle.get("Trim stale fixtures")?.project_id).toBe(folderProject?.id);
  expect(byTitle.has("Refactor queue worker")).toBe(false);
  expect(byTitle.has("Fix cache invalidation")).toBe(false);
});
