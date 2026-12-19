import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, test } from "@playwright/test";
import type { FlowRunPage } from "../../src/generated/FlowRunPage";
import type { FlowTaskArtifacts } from "../../src/generated/FlowTaskArtifacts";
import { libraryReady, startService, type Service } from "./service";

/**
 * W11, real worker `plan` and diff on the Run/Artifacts APIs and the Crew Activity task drawer (`#/crew/activity?task=...`)
 * against the real service and a real browser. The fake Claude worker emits a `TodoWrite` plan item (`plan-item`) and
 * writes, commits and reports `note.txt` (`[crew-worker:...]`), so the service stores a real `plan` activity on
 * `GET /api/crew/flow/tasks/{id}/run` and a real git diff on `GET /api/crew/flow/tasks/{id}/artifacts`. Crew workers
 * need macOS sandbox-exec or Linux Landlock/bwrap, so this spec skips on unsupported platforms.
 */

test.skip(
  process.platform !== "darwin" && process.platform !== "linux",
  "Crew workers run on macOS and Linux only (Windows and other platforms refuse them).",
);

const WINDOW = { width: 1400, height: 960 };
const PAGE_READY = 30_000;
const OUTCOME = "Write note.txt, commit it and report it. [plan-item] [crew-worker:note.txt:the note is committed]";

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
      outcome: OUTCOME,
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

test("the Run API records real plan steps and diff and Crew Activity task drawer renders the task and Build step", async ({ page }) => {
  test.setTimeout(180_000);
  await page.setViewportSize(WINDOW);

  const taskId = await startTaskWithPlan();
  const run = await service.api<FlowRunPage>("GET", `/api/crew/flow/tasks/${encodeURIComponent(taskId)}/run`);
  expect(run.plan?.length).toBeGreaterThan(0);
  expect(run.plan?.some((entry) => entry.step === "do it" && entry.status !== "completed")).toBe(true);
  const artifacts = await service.api<FlowTaskArtifacts>("GET", `/api/crew/flow/tasks/${encodeURIComponent(taskId)}/artifacts`);
  expect(artifacts.diff?.files.some((file) => file.path === "note.txt")).toBe(true);

  await page.goto(`${service.page}#/crew/activity?task=${encodeURIComponent(taskId)}`);
  const drawer = page.getByRole("dialog");
  await expect(drawer).toBeVisible({ timeout: PAGE_READY });
  await expect(drawer.getByRole("heading", { level: 2 })).toHaveText(OUTCOME, { timeout: PAGE_READY });
  await expect(drawer).toContainText("Done");
  const progress = drawer.getByRole("region", { name: "Progress" });
  await expect(progress).toBeVisible();
  await expect(progress.getByRole("listitem").filter({ hasText: "Build" })).toContainText("Done");
});
