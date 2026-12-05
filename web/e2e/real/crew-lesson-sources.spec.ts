import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type Page, type Response } from "@playwright/test";
import type { CrewEvalSamples } from "../../src/generated/CrewEvalSamples";
import type { EscapeLog } from "../../src/generated/EscapeLog";
import type { EscapeRow } from "../../src/generated/EscapeRow";
import type { LessonDetail } from "../../src/generated/LessonDetail";
import type { LessonList } from "../../src/generated/LessonList";
import { libraryReady, startService, type Service } from "./service";

/**
 * Crew lessons made by a person's escape and a person's revert, against the real service (KC5, M25), with the card's
 * evidence links followed in a real browser.
 *
 * THE MERGE ROWS ARE SEEDED. No crew task made these merges: a merge row normally comes from a passed task whose worker
 * ran, and workers are refused off macOS. The rows come from the debug-only seam `POST /api/crew/dev/seed-merges`
 * (`startService({ crewPreview: true, seedMerges: true })`), which invents no commit: this spec builds a throwaway git
 * repository and every sha the seam is given is in it. Everything after the seed is the real product path: the person's
 * escape mark and the person's Revert (the real `git revert` on the real branch) write the lessons through the same
 * learners a real merge would reach.
 *
 * Covered, one real answer per step:
 * - Escape source: `POST /api/crew/escapes/mark` on a seeded merge writes one lesson of source `escape` whose evidence
 *   is the real escape id and the merge's task id. The list read draws it; its card opens on the real detail read; the
 *   Source row's escape id is a link, clicking it reaches the Escapes page, and the real escape log read there holds
 *   that same escape id.
 * - Revert source: the Review queue's Revert (browser, real git) writes one lesson of source `revert` from the escape
 *   the revert logged. Its card draws "Revert" as the source, the escape link goes to Escapes, and the log there holds a
 *   revert-source escape for the same merge.
 * - Merge evidence is plain text by design (no link), read on both cards.
 * - The samples read on a seeded task answers one open sample for that task and carries no lesson words.
 *
 * What is not covered, honestly:
 * - Task-evidence links: only a fingerprint (repeated-failure) lesson carries a task id, and that source needs a real
 *   crew run that fails the same check on two tasks; no seam makes one, so no task link is followed here.
 * - A lesson reaching a brief from a real crew run, and a sample row a real task recorded: no worker runs here.
 */

/** The desktop window less its native title bar, as the other real specs use it. */
const WINDOW = { width: 1280, height: 792 };
/** A fresh dev server compiles the page on its first load. */
const PAGE_READY = 30_000;
const READ_TIMEOUT = 30_000;
const ESCAPE_NOTE = "The x file broke the build.";
const REVERT_REASON = "It broke the y file.";

test.describe.configure({ mode: "serial" });

let service: Service;
let token: string;
let projectId: string;
let folder: string;
let scratch: string;
let tasks: { a: string; b: string };
let merges: { a: Made; b: Made };

interface Made {
  before: string;
  merge: string;
  candidate: string;
}

const git = (...args: string[]) =>
  execFileSync("git", args, { cwd: folder, encoding: "utf8" }).trim();

/** A side branch that rewrites `file`, merged into `crew-main` with a merge commit. */
function merge(name: string, file: string, content: string): Made {
  const before = git("rev-parse", "HEAD");
  git("checkout", "-q", "-b", name);
  writeFileSync(join(folder, file), content);
  git("commit", "-q", "-am", name);
  const candidate = git("rev-parse", "HEAD");
  git("checkout", "-q", "crew-main");
  git("merge", "-q", "--no-ff", "-m", name, name);
  return { before, merge: git("rev-parse", "HEAD"), candidate };
}

function buildHistory(): { a: Made; b: Made } {
  mkdirSync(folder, { recursive: true });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "spec@example.test");
  git("config", "user.name", "Spec");
  git("config", "commit.gpgsign", "false");
  git("config", "core.hooksPath", join(scratch, "no-hooks"));
  writeFileSync(join(folder, "x.txt"), "one\n");
  writeFileSync(join(folder, "y.txt"), "y\n");
  git("add", ".");
  git("commit", "-q", "-m", "base");
  git("checkout", "-q", "-b", "crew-main");
  const a = merge("a", "x.txt", "ONE\n");
  const b = merge("b", "y.txt", "Y\n");
  git("checkout", "-q", "main");
  return { a, b };
}

test.beforeAll(async () => {
  service = await startService({ crewPreview: true, seedMerges: true });
  await libraryReady(service);
  const info = await service.api<{ crew_preview?: boolean }>(
    "GET",
    "/api/info",
  );
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);
  token = new URL(service.page).searchParams.get("token") ?? "";
  scratch = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-lesson-sources-")));
  folder = join(scratch, "project");
  merges = buildHistory();
  const project = await service.api<{ id: string }>(
    "POST",
    "/api/projects/add",
    { path: folder },
  );
  projectId = project.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  const lead = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  const seeded = await service.api<{ tasks: string[] }>(
    "POST",
    "/api/crew/dev/seed-merges",
    {
      repo: projectId,
      lead: lead.id,
      merges: [
        {
          branch: "crew-main",
          before_commit: merges.a.before,
          merge_commit: merges.a.merge,
          candidate: merges.a.candidate,
          risk: "medium",
        },
        {
          branch: "crew-main",
          before_commit: merges.b.before,
          merge_commit: merges.b.merge,
          candidate: merges.b.candidate,
          risk: "low",
        },
      ],
    },
  );
  expect(seeded.tasks).toHaveLength(2);
  tasks = { a: seeded.tasks[0]!, b: seeded.tasks[1]! };
});

test.afterAll(async () => {
  await service?.stop();
  if (scratch) rmSync(scratch, { recursive: true, force: true });
});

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
  expect(response.status(), `${label} answered ${response.status()}`).toBe(200);
  return response;
}

const lessonsUrl = () =>
  `${service.page}#/settings/crew/lessons?repo=${encodeURIComponent(projectId)}`;
const lessonPath = (id: string) =>
  `/api/crew/lessons/${encodeURIComponent(id)}`;

async function lessons(): Promise<LessonList> {
  return service.api<LessonList>(
    "GET",
    `/api/crew/lessons?repo=${encodeURIComponent(projectId)}&filter=all`,
  );
}

/** Opens a lesson's card from the list through its own Open button; the card makes the real detail read. */
async function openCard(
  page: Page,
  id: string,
  text: string,
): Promise<LessonDetail> {
  const listed = read(page, "/api/crew/lessons");
  await page.goto(lessonsUrl());
  await answered(listed, "GET /api/crew/lessons");
  const row = page.locator(".cx-lsrow").filter({ hasText: text });
  await expect(row).toBeVisible({ timeout: PAGE_READY });
  const detailRead = read(page, lessonPath(id));
  await row.getByRole("button", { name: "Open", exact: true }).click();
  const detail = (await (
    await answered(detailRead, `GET ${lessonPath(id)}`)
  ).json()) as LessonDetail;
  expect(detail.lesson.id).toBe(id);
  await expect(
    page.getByRole("heading", { name: /^Crew › Lesson/ }),
  ).toBeVisible({ timeout: PAGE_READY });
  return detail;
}

/** The card's Source value cell. */
function sourceValue(page: Page) {
  const where = page
    .locator(".cx-fbx")
    .filter({ hasText: "Where it came from" });
  return where
    .getByText("Source", { exact: true })
    .locator("xpath=following-sibling::b[1]");
}

/** Follows the escape link and checks the real escape log read answered the same escape id. */
async function followEscapeLink(page: Page, escapeId: string) {
  const link = sourceValue(page).getByRole("link", {
    name: `Escape ${escapeId}`,
    exact: true,
  });
  await expect(link).toHaveClass("cx-t10r");
  await expect(link).toHaveAttribute("href", "#/settings/crew/escapes");
  const logRead = read(page, "/api/crew/escapes");
  await link.click();
  expect(new URL(page.url()).hash, "the router's exact Escapes hash").toBe(
    "#/settings/crew/escapes",
  );
  const log = (await (
    await answered(logRead, "GET /api/crew/escapes")
  ).json()) as EscapeLog;
  const row = log.rows.find((one: EscapeRow) => one.id === escapeId);
  expect(
    row,
    "the Escapes page's real log read holds the lesson's escape id",
  ).toBeDefined();
  return row!;
}

test("a person's escape mark writes an escape lesson whose card links its escape to Escapes", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);

  const marked = await service.api<EscapeRow>(
    "POST",
    "/api/crew/escapes/mark",
    {
      project: projectId,
      merge_task_id: tasks.a,
      note: ESCAPE_NOTE,
    },
  );
  expect(marked.state).toBe("confirmed");

  const all = await lessons();
  const mine = all.lessons.filter((one) => one.source === "escape");
  expect(mine, "one escape lesson from one mark").toHaveLength(1);
  const lesson = mine[0]!;
  expect(lesson.evidence).toEqual([
    { kind: "escape", id: marked.id },
    { kind: "merge", id: tasks.a },
  ]);

  const detail = await openCard(page, lesson.id, lesson.text);
  expect(detail.evidence).toEqual(lesson.evidence);
  const source = sourceValue(page);
  await expect(source).toContainText(`Escape ${marked.id}`);
  // Merge evidence is plain text: no link carries it.
  await expect(source.getByRole("link")).toHaveCount(1);
  await expect(source).toContainText(`Revert ${tasks.a}`);

  const row = await followEscapeLink(page, marked.id);
  expect(row.merge_task_id).toBe(tasks.a);
  expect(row.source).not.toBe("revert");
});

test("a person's Revert in Review writes a revert lesson whose card links its escape to Escapes", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  const before = new Set((await lessons()).lessons.map((one) => one.id));

  await page.goto(`${service.page}#/crew/review`);
  const card = page.locator(`article[aria-label$="${merges.b.candidate}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await card.getByRole("button", { name: "Revert", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Revert this merge" });
  await expect(dialog).toBeVisible();
  const reason = dialog.getByRole("textbox");
  if ((await reason.count()) > 0) await reason.first().fill(REVERT_REASON);
  const reverting = write(
    page,
    "POST",
    `/api/crew/autopilot/review/${encodeURIComponent(tasks.b)}/revert`,
  );
  await dialog
    .getByRole("button", { name: "Open the revert", exact: true })
    .click();
  expect((await reverting).status(), "the real revert answers 200").toBe(200);
  expect(
    git("show", "crew-main:y.txt"),
    "real git moved: y.txt is back at its base",
  ).toBe("y");

  const fresh = (await lessons()).lessons.filter((one) => !before.has(one.id));
  expect(fresh, "one revert lesson from one revert").toHaveLength(1);
  const lesson = fresh[0]!;
  expect(lesson.source).toBe("revert");
  expect(lesson.evidence.map((one) => one.kind)).toEqual(["escape", "merge"]);
  expect(lesson.evidence[1]!.id).toBe(tasks.b);
  const escapeId = lesson.evidence[0]!.id;

  const detail = await openCard(page, lesson.id, lesson.text);
  expect(detail.evidence).toEqual(lesson.evidence);
  const where = page
    .locator(".cx-fbx")
    .filter({ hasText: "Where it came from" });
  await expect(
    where
      .getByText("Learned from", { exact: true })
      .locator("xpath=following-sibling::b[1]"),
  ).toHaveText("Revert");
  const source = sourceValue(page);
  await expect(source.getByRole("link")).toHaveCount(1);
  await expect(source).toContainText(`Revert ${tasks.b}`);

  const row = await followEscapeLink(page, escapeId);
  expect(row.merge_task_id).toBe(tasks.b);
  expect(row.source, "the escape the revert logged is revert-sourced").toBe(
    "revert",
  );
});

test("the samples read on a seeded task answers its one open sample and carries no lesson words", async () => {
  const body = await service.api<CrewEvalSamples>(
    "GET",
    `/api/crew/tasks/${encodeURIComponent(tasks.a)}/samples`,
  );
  expect(body.task_id).toBe(tasks.a);
  expect(Array.isArray(body.samples)).toBe(true);
  // The seed creates the task through the store's own writer, so the task has its one sample; no worker ran, so it has no
  // outcome, no finish time, no lessons and no engine.
  expect(body.samples).toHaveLength(1);
  expect(body.samples[0]).toMatchObject({
    task_id: tasks.a,
    kind: "implement",
    had_lessons: false,
    lesson_ids: [],
    left_out_ids: [],
    outcome: null,
    stop_reason: null,
    finished_at: null,
  });
  const text = JSON.stringify(body);
  for (const one of (await lessons()).lessons)
    expect(text).not.toContain(one.text);
  const response = await fetch(
    `${service.url}/api/crew/tasks/${encodeURIComponent(tasks.a)}/samples`,
    {
      headers: { Authorization: `Bearer ${token}` },
    },
  );
  expect(response.status).toBe(200);
});
