import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, test } from "@playwright/test";
import type { FlowRunPage } from "../../src/generated/FlowRunPage";
import type { FlowTaskArtifacts } from "../../src/generated/FlowTaskArtifacts";
import { libraryReady, startService, type Service } from "./service";

/**
 * W11, the Run page and its Plan and Diff exports/chooser (`runpage-plan-long`, `runpage-publish-menu`, `runpage-publish-preview`)
 * against the real service and a real browser. The fake Claude worker emits a `TodoWrite` plan item (`plan-item`) and
 * writes, commits and reports `note.txt` (`[crew-worker:...]`), so the service stores a real `plan` activity on
 * `GET /api/crew/flow/tasks/{id}/run` and a real git diff on `GET /api/crew/flow/tasks/{id}/artifacts`. Crew workers
 * run on macOS only, so this spec skips elsewhere.
 */

test.skip(process.platform !== "darwin", "Crew workers run on macOS only.");

const WINDOW = { width: 1400, height: 960 };
const PAGE_READY = 30_000;

let scratch: string;
let previousTmp: string | undefined;
let service: Service;
let projectId: string;

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });

test.beforeAll(async () => {
  previousTmp = process.env.TMPDIR;
  process.env.TMPDIR = realpathSync(tmpdir());
  scratch = mkdtempSync(join(tmpdir(), "orbyn-w11-runpage-"));
  const checkout = join(scratch, "project");
  mkdirSync(checkout);
  git(checkout, "init", "-q", "-b", "main");
  git(checkout, "config", "user.email", "test@example.com");
  git(checkout, "config", "user.name", "Test");
  git(checkout, "config", "commit.gpgsign", "false");
  writeFileSync(join(checkout, "base.txt"), "base\n");
  git(checkout, "add", ".");
  git(checkout, "commit", "-q", "-m", "base");

  service = await startService({ crewPreview: true, fakeEngines: true, env: { ORBYN_FAKE_CHECKOUT: checkout } });
  await libraryReady(service);
  mkdirSync(join(dirname(service.dataDir), "claude"), { recursive: true });
  const project = await service.api<{ id: string }>("POST", "/api/projects/add", { path: checkout });
  await service.api("POST", `/api/projects/${project.id}/trust`);
  projectId = project.id;
});

test.afterAll(async () => {
  await service?.stop();
  if (scratch) rmSync(scratch, { recursive: true, force: true });
  if (previousTmp === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = previousTmp;
});

async function startTaskWithPlan(): Promise<string> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Crew lead" });
  const call = {
    brief: {
      kind: "implement",
      outcome: "Write note.txt, commit it and report it. [plan-item] [crew-worker:note.txt:the note is committed]",
      inputs: [],
      files: [{ path: "note.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The note is committed."],
      budget: { turns: 10, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: { checks: [{ id: "chk-ok", kind: "command", params: { run: "true" }, proves: "The command exits 0." }], protected_paths: [] },
  };
  await service.api("POST", `/api/threads/${thread.id}/runs`, { prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]` });
  await expect
    .poll(async () => (await service.api<{ last_run_state: string | null }>("GET", `/api/threads/${thread.id}`)).last_run_state, { timeout: 30_000 })
    .toBe("completed");
  const board = await service.api<{ columns: { cards: { id: string }[] }[] }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(thread.id)}`);
  const card = board.columns.flatMap((column) => column.cards)[0];
  expect(card, "the task this lead started is on its board").toBeTruthy();
  const taskId = card!.id;
  await expect
    .poll(async () => (await service.api<FlowRunPage>("GET", `/api/crew/flow/tasks/${encodeURIComponent(taskId)}/run`)).state, { timeout: 90_000 })
    .toBe("passed");
  return taskId;
}

test("the Run page reads real plan steps and diff and toggles Plan and Diff in the save-or-copy chooser and preview", async ({ page, context }) => {
  test.setTimeout(180_000);
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.setViewportSize(WINDOW);

  const taskId = await startTaskWithPlan();
  const run = await service.api<FlowRunPage>("GET", `/api/crew/flow/tasks/${encodeURIComponent(taskId)}/run`);
  expect(run.plan?.length).toBeGreaterThan(0);
  const artifacts = await service.api<FlowTaskArtifacts>("GET", `/api/crew/flow/tasks/${encodeURIComponent(taskId)}/artifacts`);
  expect(artifacts.diff?.files.some((file) => file.path === "note.txt")).toBe(true);

  await page.goto(`${service.page}#/crew/flow/task/${encodeURIComponent(taskId)}`);
  const openRunPage = page.getByRole("button", { name: "Run page" });
  await expect(openRunPage).toBeVisible({ timeout: PAGE_READY });
  await openRunPage.click();

  const region = page.getByRole("region", { name: "Run page" });
  await expect(region).toBeVisible({ timeout: PAGE_READY });
  const planSection = region.getByLabel("Plan");
  await expect(planSection.getByText("do it")).toBeVisible();
  await expect(planSection.getByText("1 step · 0 done")).toBeVisible();

  await region.getByRole("button", { name: "Copy PR comment" }).click();
  const dialog = page.getByRole("dialog", { name: "Save or copy this run" });
  await expect(dialog).toBeVisible();
  const planCheckbox = dialog.getByRole("checkbox", { name: "Plan" });
  await expect(planCheckbox).toBeEnabled();
  await expect(planCheckbox).toBeChecked();
  const diffCheckbox = dialog.getByRole("checkbox", { name: "Diff" });
  await expect(diffCheckbox).toBeEnabled();
  await expect(diffCheckbox).toBeChecked();

  await expect(dialog.getByRole("checkbox", { name: "Share a link" })).toBeDisabled();
  await expect(dialog.getByRole("checkbox", { name: "Share a link" })).toHaveAttribute("title", "Requires a hosted share link");
  await dialog.getByRole("button", { name: "Preview what is saved or copied" }).click();
  const preview = page.getByRole("dialog", { name: "Preview: what is saved or copied" });
  await expect(preview.getByRole("cell", { name: "Plan, 1 step" })).toBeVisible();
  await expect(preview.getByRole("cell", { name: "Diff, 1 file" })).toBeVisible();
  const markdownPreview = preview.getByLabel("The comment, as Markdown");
  await expect(markdownPreview).toContainText("Plan: 1 step · 0 done");
  await expect(markdownPreview).toContainText("Diff: 1 file");
  await expect(markdownPreview).toContainText("note.txt");

  await preview.getByRole("button", { name: "Back" }).click();
  await dialog.getByRole("checkbox", { name: "Plan" }).uncheck();
  await dialog.getByRole("checkbox", { name: "Diff" }).uncheck();
  await expect(dialog.getByRole("checkbox", { name: "Share a link" })).toBeDisabled();
  await expect(dialog.getByRole("checkbox", { name: "Share a link" })).toHaveAttribute("title", "Requires a hosted share link");
  await dialog.getByRole("button", { name: "Preview what is saved or copied" }).click();
  await expect(preview.getByRole("cell", { name: /^Plan/ })).toHaveCount(0);
  await expect(preview.getByRole("cell", { name: /^Diff/ })).toHaveCount(0);
  await expect(preview.getByText("Not included").locator("..")).toContainText("Plan, Diff");
  await expect(markdownPreview).not.toContainText("Plan:");
  await expect(markdownPreview).not.toContainText("Diff:");

  await preview.getByRole("button", { name: "Copy PR comment" }).click();
  await expect(region.getByRole("status")).toContainText("Copied to the clipboard");

  await region.getByRole("button", { name: "Verify" }).click();
  await expect(region.getByText(/^Verified · signed at /)).toBeVisible();
});
