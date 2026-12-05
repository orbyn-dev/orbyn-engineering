import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { LessonDetail } from "../../src/generated/LessonDetail";
import type { LessonList } from "../../src/generated/LessonList";
import { libraryReady, startService, type Service } from "./service";

/**
 * M25: the lesson card's task-evidence links, drawn in a real browser from a lesson a real crew run wrote. Two crew tasks
 * of one repository, each under its own lead, run the fake Claude worker to the same repeated failure (the Rust twin is
 * `a_failure_repeated_on_two_crew_tasks_writes_a_lesson_a_third_brief_carries_as_data` in crates/orbynd/tests/crew_worker.rs):
 * every task takes the core's retry, its one change of approach and the repeated-failure stop on one failing check, so
 * the loop guard stores one fingerprint on both and the second task's failure writes one repeated-failure lesson whose
 * evidence names both tasks. Nothing is seeded: the lesson comes from the two runs.
 *
 * Covered: the lessons list draws that one lesson, the card draws a "Task <id>" link for each of the two tasks with the
 * crew task page href, and each link, clicked, moves the hash to its own route.
 *
 * Fixed in #2659: the link opens the crew task page.
 *
 * Not covered: escape and revert lessons (they need a crew task merged through Review and a person's logged escape or
 * revert; the only seam, `seed-merges`, stores rows no task made).
 *
 * The crew worker runs on macOS only, so this spec skips elsewhere.
 */

test.skip(process.platform !== "darwin", "A crew worker runs on macOS only.");

const WINDOW = { width: 1280, height: 792 };
const PAGE_READY = 30_000;
const DIRECTIVE = "[crew-worker:note.txt:the note is committed]";

let service: Service;
let projectId: string;
let projectName: string;
let scratch: string;
let previousTmp: string | undefined;

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, stdio: "ignore" });

test.beforeAll(async () => {
  // The service refuses to restrict a worker to a config folder that goes through a link, and macOS's temp folder
  // (/var/folders) is one: the service's own folders are made under the real path.
  previousTmp = process.env.TMPDIR;
  process.env.TMPDIR = realpathSync(tmpdir());
  scratch = mkdtempSync(join(tmpdir(), "orbyn-m25b-"));
  // The worker commits in this checkout, so the service must read the same one: a real project with one base commit.
  const checkout = join(scratch, "project");
  mkdirSync(checkout);
  git(checkout, "init", "-q", "-b", "main");
  git(checkout, "config", "user.email", "test@example.com");
  git(checkout, "config", "user.name", "Test");
  git(checkout, "config", "commit.gpgsign", "false");
  writeFileSync(join(checkout, "base.txt"), "base\n");
  git(checkout, "add", ".");
  git(checkout, "commit", "-q", "-m", "base");

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    env: { ORBYN_FAKE_CHECKOUT: checkout },
  });
  await libraryReady(service);
  // The service restricts a crew worker to its engine's config folder, which must exist (the profile only names it).
  mkdirSync(join(dirname(service.dataDir), "claude"), { recursive: true });
  const project = await service.api<{ id: string; name: string }>(
    "POST",
    "/api/projects/add",
    { path: checkout },
  );
  await service.api("POST", `/api/projects/${project.id}/trust`);
  projectId = project.id;
  projectName = project.name;
  const info = await service.api<{ crew_preview?: boolean }>(
    "GET",
    "/api/info",
  );
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);
});

test.afterAll(async () => {
  await service?.stop();
  if (scratch) rmSync(scratch, { recursive: true, force: true });
  if (previousTmp === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = previousTmp;
});

async function lead(title: string): Promise<string> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
  });
  return thread.id;
}

async function cardIds(): Promise<string[]> {
  const crews = await service.api<{ crews: { id: string }[] }>(
    "GET",
    "/api/crew/flow/crews",
  );
  const ids: string[] = [];
  for (const crew of crews.crews) {
    const board = await service.api<{ columns: { cards: { id: string }[] }[] }>(
      "GET",
      `/api/crew/flow/board?crew=${encodeURIComponent(crew.id)}`,
    );
    ids.push(
      ...board.columns.flatMap((column) => column.cards.map((card) => card.id)),
    );
  }
  return ids;
}

/** A lead starts one failing worker task through `crew_start`; answers the new task's id once its run has stopped. */
async function failingTask(leadId: string): Promise<string> {
  const before = new Set(await cardIds());
  const call = {
    brief: {
      kind: "implement",
      outcome: `Write note.txt, commit it and report it. ${DIRECTIVE}`,
      inputs: [],
      files: [{ path: "note.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The note is committed."],
      budget: { turns: 10, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: "chk-ok",
          kind: "command",
          params: { run: "exit 1" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
  };
  await service.api("POST", `/api/threads/${leadId}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  let task = "";
  await expect
    .poll(
      async () => {
        task = (await cardIds()).find((id) => !before.has(id)) ?? "";
        return task;
      },
      { timeout: 30_000 },
    )
    .not.toBe("");
  // The task moves through failed and changed_approach on the retry and the one change of approach before it stops.
  await expect
    .poll(
      async () =>
        (
          await service.api<{ state: string }>(
            "GET",
            `/api/crew/flow/tasks/${encodeURIComponent(task)}/run`,
          )
        ).state,
      { timeout: 120_000 },
    )
    .toBe("stopped");
  return task;
}

const taskLink = (page: Page, id: string) =>
  page.getByRole("link", { name: `Task ${id}`, exact: true });

test.describe.configure({ mode: "serial" });

let first = "";
let second = "";

test("the lesson two real crew tasks wrote draws a link to each task, and each link moves to its route", async ({
  page,
}) => {
  test.setTimeout(300_000);
  await page.setViewportSize(WINDOW);

  first = await failingTask(await lead("Lead one"));
  // One task alone is no repeated failure.
  const alone = await service.api<LessonList>(
    "GET",
    `/api/crew/lessons?repo=${encodeURIComponent(projectId)}&filter=all`,
  );
  expect(alone.lessons, "one failed task wrote no lesson").toHaveLength(0);
  second = await failingTask(await lead("Lead two"));
  expect(second).not.toBe(first);

  const listed = await service.api<LessonList>(
    "GET",
    `/api/crew/lessons?repo=${encodeURIComponent(projectId)}&filter=all`,
  );
  expect(
    listed.lessons,
    "the second failure wrote exactly one lesson",
  ).toHaveLength(1);
  const lesson = listed.lessons[0]!;
  expect(lesson.source).toBe("fingerprint");
  const detail = await service.api<LessonDetail>(
    "GET",
    `/api/crew/lessons/${encodeURIComponent(lesson.id)}?repo=${encodeURIComponent(projectId)}`,
  );
  expect(detail.evidence.map((one) => [one.kind, one.id])).toEqual([
    ["task", first],
    ["task", second],
  ]);

  // The Lessons list in the browser draws the lesson from the real run.
  await page.goto(
    `${service.page}#/settings/crew/lessons?repo=${encodeURIComponent(projectId)}`,
  );
  await expect(
    page.getByRole("heading", { name: `This repository · ${projectName}` }),
  ).toBeVisible({ timeout: PAGE_READY });
  const row = page.locator(".cx-lsrow");
  await expect(row).toHaveCount(1, { timeout: PAGE_READY });
  await row.getByRole("button", { name: "Open", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: /^Crew › Lesson/ }),
  ).toBeVisible({ timeout: PAGE_READY });

  // The card's Source row names both tasks, each a link.
  const where = page
    .locator(".cx-fbx")
    .filter({ hasText: "Where it came from" });
  await expect(where).toBeVisible();
  for (const id of [first, second]) {
    const link = taskLink(page, id);
    await expect(link).toBeVisible();
    await expect(link).toHaveClass("cx-t10r");
    await expect(link).toHaveAttribute(
      "href",
      `#/crew/flow/task/${encodeURIComponent(id)}`,
    );
  }

  // Each link moves the hash to its own route (what the page shows there is the next test).
  for (const id of [first, second]) {
    await taskLink(page, id).click();
    await expect
      .poll(() => new URL(page.url()).hash)
      .toBe(`#/crew/flow/task/${encodeURIComponent(id)}`);
    await page.goBack();
    await expect(
      page.getByRole("heading", { name: /^Crew › Lesson/ }),
    ).toBeVisible({ timeout: PAGE_READY });
  }
});

/**
 * The link's route is the crew task page, not a thread (a task id, `sha256:...`, is not a thread id: that was #2659, which
 * answered "Thread not found"). Each link shows the task's Flow page and never the not-found page.
 */
test("each task link opens its task, not Thread not found", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  for (const id of [first, second]) {
    await page.goto(
      `${service.page}#/crew/flow/task/${encodeURIComponent(id)}`,
    );
    await expect(page.getByRole("region", { name: "Flow" })).toBeVisible({
      timeout: PAGE_READY,
    });
    await expect(page.getByText("Thread not found")).toHaveCount(0);
  }
});
