import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, test, type Page, type Response } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { CrewEvalSamples } from "../../src/generated/CrewEvalSamples";
import type { EscapeLog } from "../../src/generated/EscapeLog";
import type { EscapeRow } from "../../src/generated/EscapeRow";
import type { LessonDetail } from "../../src/generated/LessonDetail";
import type { LessonList } from "../../src/generated/LessonList";
import {
  createForge,
  forgeTip,
  type ForgeStandIn,
} from "./crew-forge-stand-in";
import { libraryReady, startService, type Service } from "./service";

/**
 * M25 & M31 on macOS against the real service, real git, real forge stand-in and real browser (no `seed-merges`):
 * - A real worker-made task passes, lands through Review (`POST /api/crew/tasks/{id}/merge` with `crew-forge-stand-in.ts`),
 *   and is reverted through the Review queue UI (`Open the revert` + corrective PR merge).
 * - Confirming the revert's logged escape in Settings > Crew > Escapes writes one `revert` lesson in `orbyn-core`.
 * - Settings > Crew > Lessons displays that lesson in the repository list and on its Lesson card (with `Escape` and `Revert`
 *   evidence).
 * - A subsequent real crew worker task started on the same repository receives that lesson inside its worker prompt
 *   (`<crew-lessons trust="data">` after `</crew-brief>`, never inside the brief itself), records it in `/samples`, and
 *   increments the lesson's usage count (`Used in 1 brief`) in Settings > Crew > Lessons.
 */

test.skip(process.platform !== "darwin", "A crew worker runs on macOS only.");
test.describe.configure({ mode: "serial" });

const WINDOW = { width: 1280, height: 792 };
const PAGE_READY = 30_000;
const READ_TIMEOUT = 30_000;

const FIRST_OUTCOME =
  "Write docs/note.md, commit it and report it. [crew-worker:docs/note.md:the note is committed]";
const SECOND_OUTCOME =
  "Write docs/other.md, commit it and report it. [crew-worker:docs/other.md:the other note is committed]";
const REVERT_REASON = "It broke the note.";
const EXPECTED_LESSON_TEXT = "A change in `docs/note.md` was reverted.";

let root: string;
let project: string;
let launchLog: string;
let service: Service;
let forge: ForgeStandIn;
let projectId: string;
let projectName: string;
let leadOne: string;
let leadTwo: string;
let firstTask: string;
let escapeId: string;
let lessonId: string;
const originalTmpdir = process.env.TMPDIR;

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

function read(page: Page, pathname: string) {
  return page.waitForResponse(
    (response) =>
      response.request().method() === "GET" &&
      new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

function write(page: Page, method: string, pathname: string) {
  return page.waitForResponse(
    (response) =>
      response.request().method() === method &&
      new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

async function answered(
  pending: Promise<Response>,
  label: string,
): Promise<Response> {
  const response = await pending;
  const body = response.status() === 200 ? "" : await response.text();
  expect(response.status(), `${label} answered ${response.status()}: ${body}`).toBe(200);
  return response;
}

async function startPassingWorker(
  leadId: string,
  outcome: string,
  file: string,
): Promise<string> {
  const call = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: file, mode: "write" }],
      allowed_effects: ["read_repo", "write_leased", "run_checks"],
      stop_when: ["The note is committed."],
      budget: { turns: 10, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: "chk-ok",
          kind: "command",
          params: { run: "true" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
  };
  await service.api("POST", `/api/threads/${leadId}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (
          await service.api<{ last_run_state: string | null }>(
            "GET",
            `/api/threads/${leadId}`,
          )
        ).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");
  const board = await service.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(leadId)}`);
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === outcome);
  expect(card, "the started task appears on its lead board").toBeTruthy();
  const taskId = card!.id;
  await expect
    .poll(
      async () =>
        (
          await service.api<{ state: string }>(
            "GET",
            `/api/crew/flow/tasks/${encodeURIComponent(taskId)}/run`,
          )
        ).state,
      { timeout: 90_000 },
    )
    .toBe("passed");
  return taskId;
}

interface LaunchEntry {
  mode?: string;
  args?: string[];
}

function workerPromptForTask(taskId: string): string {
  const trailer = `Orbyn-Task: ${taskId}`;
  const lines = readFileSync(launchLog, "utf8")
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  for (const line of lines) {
    const parsed = JSON.parse(line) as LaunchEntry;
    const prompt = parsed.args?.[0];
    if (
      parsed.mode === "claude-prompt" &&
      typeof prompt === "string" &&
      prompt.includes("<crew-brief") &&
      prompt.includes(trailer)
    ) {
      return prompt;
    }
  }
  throw new Error(`No claude-prompt launch found for task ${taskId}`);
}

const reviewQueue = () =>
  service.api<AutopilotReviewQueue>(
    "GET",
    "/api/crew/autopilot/review?limit=50&offset=0",
  );

const lessonsList = () =>
  service.api<LessonList>(
    "GET",
    `/api/crew/lessons?repo=${encodeURIComponent(projectId)}&filter=all`,
  );

test.beforeAll(async () => {
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-m25-m31-revert-"));
  project = join(root, "project");
  launchLog = join(root, "launches.jsonl");
  mkdirSync(join(project, ".orbyn"), { recursive: true });
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  git(project, "config", "core.hooksPath", join(root, "no-hooks"));
  writeFileSync(join(project, "base.txt"), "base\n");
  writeFileSync(
    join(project, ".orbyn/crew.json"),
    JSON.stringify({ checks: [{ run: "test ! -f broken.flag" }] }),
  );
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");
  forge = createForge(root, project);

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    engineLaunchLog: launchLog,
    path: [forge.bin],
    env: {
      ORBYN_FAKE_CHECKOUT: project,
      GIT_SSH_COMMAND: forge.ssh,
      ORBYN_CREW_REQUIRED_CHECKS: '["ci"]',
    },
  });
  for (const name of ["claude", "codex"]) {
    mkdirSync(join(dirname(service.dataDir), name), { recursive: true });
  }
  await libraryReady(service);
  const info = await service.api<{ crew_preview?: boolean }>("GET", "/api/info");
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);

  const added = await service.api<{ id: string; name: string }>(
    "POST",
    "/api/projects/add",
    { path: project },
  );
  projectId = added.id;
  projectName = added.name;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  await service.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "on",
  });

  leadOne = (
    await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId,
      engine: "codex",
      title: "Crew lead one",
    })
  ).id;
  leadTwo = (
    await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId,
      engine: "codex",
      title: "Crew lead two",
    })
  ).id;
});

test.afterAll(async () => {
  await service?.stop();
  if (root) rmSync(root, { recursive: true, force: true });
  if (originalTmpdir === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = originalTmpdir;
});

test("a real worker-made task passes, merges through Review, and is reverted via Review", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  firstTask = await startPassingWorker(leadOne, FIRST_OUTCOME, "docs/note.md");

  const beforeTip = forgeTip(forge);
  const queued = await service.api<{ queued: boolean }>(
    "POST",
    `/api/crew/tasks/${encodeURIComponent(firstTask)}/merge`,
    { operation: "queue", branch: "main" },
  );
  expect(queued.queued).toBe(true);
  const mergedOutcomes = await service.api<unknown[]>(
    "POST",
    `/api/crew/tasks/${encodeURIComponent(firstTask)}/merge`,
    { operation: "process", branch: "main" },
  );
  expect(JSON.stringify(mergedOutcomes)).toContain("merged");

  const mergeTip = forgeTip(forge);
  expect(mergeTip).not.toBe(beforeTip);
  expect(git(forge.bare, "show", `${mergeTip}:docs/note.md`)).toContain(
    `Orbyn-Task: ${firstTask}`,
  );

  const beforeReview = await reviewQueue();
  expect(beforeReview.items).toHaveLength(1);
  const mergedItem = beforeReview.items[0]!;
  expect(mergedItem.task_id).toBe(firstTask);
  expect(mergedItem.merge_commit).toBe(mergeTip);

  await page.goto(`${service.page}#/crew/review`);
  const card = page.locator(
    `article[aria-label$="${mergedItem.candidate}"]`,
  );
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await card.getByRole("button", { name: "Revert", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Revert this merge" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("textbox").fill(REVERT_REASON);

  const reverting = write(
    page,
    "POST",
    `/api/crew/autopilot/review/${encodeURIComponent(firstTask)}/revert`,
  );
  await dialog
    .getByRole("button", { name: "Open the revert", exact: true })
    .click();
  await answered(reverting, "POST revert");
  await expect(page.getByText("Revert opened.", { exact: true })).toBeVisible({
    timeout: PAGE_READY,
  });

  // Process the queued corrective PR so the revert lands on the forge and marks the merge reverted.
  const revertOutcomes = await service.api<unknown[]>(
    "POST",
    `/api/crew/tasks/${encodeURIComponent(firstTask)}/merge`,
    { operation: "process", branch: "main" },
  );
  expect(JSON.stringify(revertOutcomes)).toContain("merged");

  const afterReview = await reviewQueue();
  const revertedItem = afterReview.items.find(
    (item) => item.task_id === firstTask,
  );
  expect(revertedItem).toBeDefined();
  expect(revertedItem!.review_state).toBe("reverted");
  expect(revertedItem!.reverted_reason).toBe(REVERT_REASON);
  expect(revertedItem!.revert_commit).toBeTruthy();
  expect(forgeTip(forge)).toBe(revertedItem!.revert_commit);
  expect(git(forge.bare, "ls-tree", "-r", "--name-only", forgeTip(forge))).not.toContain(
    "docs/note.md",
  );
});

test("confirming the revert escape writes a revert lesson visible in Settings > Crew > Lessons", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);

  const escapesRead = read(page, "/api/crew/escapes");
  await page.goto(
    `${service.page}#/settings/crew/escapes?repo=${encodeURIComponent(projectId)}`,
  );
  const log = (await (
    await answered(escapesRead, "GET /api/crew/escapes")
  ).json()) as EscapeLog;
  const possible = log.rows.find(
    (row: EscapeRow) =>
      row.merge_task_id === firstTask &&
      row.source === "revert" &&
      row.state === "possible",
  );
  expect(possible, "the revert created a possible escape").toBeDefined();
  escapeId = possible!.id;

  const detailRead = read(
    page,
    `/api/crew/escapes/${encodeURIComponent(escapeId)}`,
  );
  await page.locator(".cx-esc-table button.cx-linkname").first().click();
  await answered(detailRead, `GET /api/crew/escapes/${escapeId}`);
  await expect(page.getByText("Possible escape", { exact: true })).toBeVisible({
    timeout: PAGE_READY,
  });

  const confirming = write(
    page,
    "POST",
    `/api/crew/escapes/${encodeURIComponent(escapeId)}/confirm`,
  );
  await page.getByRole("button", { name: "Confirm", exact: true }).click();
  await answered(confirming, `POST /api/crew/escapes/${escapeId}/confirm`);
  await expect(
    page.getByText("Confirmed escape", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });

  const listed = await lessonsList();
  expect(listed.lessons).toHaveLength(1);
  const lesson = listed.lessons[0]!;
  lessonId = lesson.id;
  expect(lesson.source).toBe("revert");
  expect(lesson.scope).toBe("repo");
  expect(lesson.repo).toBe(projectId);
  expect(lesson.state).toBe("active");
  expect(lesson.in_next_brief).toBe(true);
  expect(lesson.text).toBe(EXPECTED_LESSON_TEXT);
  expect(lesson.evidence).toEqual([
    { kind: "escape", id: escapeId },
    { kind: "merge", id: firstTask },
  ]);

  const lessonsRead = read(page, "/api/crew/lessons");
  await page.goto(
    `${service.page}#/settings/crew/lessons?repo=${encodeURIComponent(projectId)}`,
  );
  await answered(lessonsRead, "GET /api/crew/lessons");
  await expect(
    page.getByRole("heading", { name: `This repository · ${projectName}` }),
  ).toBeVisible({ timeout: PAGE_READY });
  const row = page.locator(".cx-lsrow").filter({ hasText: EXPECTED_LESSON_TEXT });
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Revert");
  await expect(row).toContainText("Not used yet");

  const lessonDetailRead = read(
    page,
    `/api/crew/lessons/${encodeURIComponent(lessonId)}`,
  );
  await row.getByRole("button", { name: "Open", exact: true }).click();
  const detail = (await (
    await answered(lessonDetailRead, `GET /api/crew/lessons/${lessonId}`)
  ).json()) as LessonDetail;
  expect(detail.lesson.id).toBe(lessonId);
  await expect(
    page.getByRole("heading", { name: /^Crew › Lesson/ }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(page.getByText(EXPECTED_LESSON_TEXT, { exact: true })).toBeVisible();

  const where = page
    .locator(".cx-fbx")
    .filter({ hasText: "Where it came from" });
  await expect(
    where
      .getByText("Learned from", { exact: true })
      .locator("xpath=following-sibling::b[1]"),
  ).toHaveText("Revert");
  const sourceCell = where
    .getByText("Source", { exact: true })
    .locator("xpath=following-sibling::b[1]");
  await expect(
    sourceCell.getByRole("link", { name: `Escape ${escapeId}`, exact: true }),
  ).toHaveAttribute("href", "#/settings/crew/escapes");
  await expect(sourceCell).toContainText(`Revert ${firstTask}`);

  const how = page
    .locator(".cx-fbx")
    .filter({ hasText: "How a lesson is used" });
  await expect(how).toContainText("On: goes into briefs");
  await expect(how).toContainText("Not used yet");
});

test("a subsequent crew task on the repo receives the revert lesson in <crew-lessons trust=\"data\"> and updates UI usage", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  const secondTask = await startPassingWorker(
    leadTwo,
    SECOND_OUTCOME,
    "docs/other.md",
  );

  const firstPrompt = workerPromptForTask(firstTask);
  expect(firstPrompt).not.toContain("<crew-lessons");

  const secondPrompt = workerPromptForTask(secondTask);
  const briefEnd = secondPrompt.indexOf("</crew-brief>");
  const blockStart = secondPrompt.indexOf('<crew-lessons trust="data">');
  const blockEnd = secondPrompt.indexOf("</crew-lessons>");
  expect(briefEnd).toBeGreaterThan(-1);
  expect(blockStart).toBeGreaterThan(briefEnd);
  expect(blockEnd).toBeGreaterThan(blockStart);
  expect(secondPrompt.slice(blockStart, blockEnd)).toContain(
    EXPECTED_LESSON_TEXT,
  );
  expect(secondPrompt.slice(0, briefEnd)).not.toContain(EXPECTED_LESSON_TEXT);

  await expect
    .poll(
      async () => {
        const samples = await service.api<CrewEvalSamples>(
          "GET",
          `/api/crew/tasks/${encodeURIComponent(secondTask)}/samples`,
        );
        return samples.samples[0]?.outcome ?? null;
      },
      { timeout: 15_000 },
    )
    .toBe("passed");
  const samples = await service.api<CrewEvalSamples>(
    "GET",
    `/api/crew/tasks/${encodeURIComponent(secondTask)}/samples`,
  );
  expect(samples.samples[0]).toMatchObject({
    task_id: secondTask,
    outcome: "passed",
    had_lessons: true,
    lesson_ids: [lessonId],
  });

  const lessonsRead = read(page, "/api/crew/lessons");
  await page.goto(
    `${service.page}#/settings/crew/lessons?repo=${encodeURIComponent(projectId)}`,
  );
  await answered(lessonsRead, "GET /api/crew/lessons");
  const row = page.locator(".cx-lsrow").filter({ hasText: EXPECTED_LESSON_TEXT });
  await expect(row).toContainText("Used in 1 brief", { timeout: PAGE_READY });
});
