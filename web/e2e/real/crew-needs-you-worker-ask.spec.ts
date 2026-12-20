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
import { expect, test, type Page } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { CrewDashboard } from "../../src/generated/CrewDashboard";
import type { FlowRunPage } from "../../src/generated/FlowRunPage";
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import type { QuestionRequest } from "../../src/generated/QuestionRequest";
import { expectNoRawId, expectTitled } from "./needs-you-title";
import { libraryReady, startService, type Service } from "./service";

/**
 * M23, a crew WORKER's own question, against the real service and a real browser. The worker is the fake Claude, which asks the
 * person through `AskUserQuestion` the way a real engine does (`[crew-ask:<text>]` in the brief's outcome, see
 * `crates/orbynd/src/bin/orbyn_fake_engine/crew_worker.rs`) and then writes, commits and reports one file once it is answered.
 * Crew workers run on macOS and Linux, so this spec skips on Windows and other platforms. Nothing is written to the store from here.
 *
 * The question is one item of the one needs-you field (`task_needs_person`, the worker's words), read from the live pending
 * question; the Inbox draws the existing "Asked you a question" row, Crew Activity, the Review queue read, the dashboard read
 * and the sidebar read the same field, and it leaves with the question: answered in the worker's thread, or when the task is cancelled.
 *
 * The answer is given in the app, in the worker's own thread: the Inbox row carries Open thread only, as every question row does, and
 * the worker's thread draws the existing question card (options and free text) in place of its read-only "Runs on its own" bar
 * while the question waits; answering or clearing it brings the bar back. A question the service's secret scan hid is one line
 * and a masked answer box. Not covered: several questions pending at once (the fake worker asks one at a time and blocks on it,
 * so the "first (and N more)" count is covered by jsdom tests only).
 *
 * Set `ORBYN_E2E_SHOTS` to a folder to have the states saved there as PNG files.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const ASKED = "Which target wins when both next and returnTo are set?";
const HIDDEN_LINE = "Hidden: it looked like a key or a token.";
const HOSTILE = "<img src=x onerror=alert(1)> and **bold** text";
// The service sends the text with its opening angle bracket escaped; a window draws exactly what it sends, as plain text.
const HOSTILE_SENT = "&lt;img src=x onerror=alert(1)> and **bold** text";

let root: string;
let project: string;
let service: Service;
let projectId: string;
const originalTmpdir = process.env.TMPDIR;

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin" && process.platform !== "linux", "Crew workers run on macOS and Linux only (Windows and other platforms refuse them).");

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

test.beforeAll(async () => {
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-m23-ask-"));
  project = join(root, "project");
  mkdirSync(project);
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "base.txt"), "base\n");
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    env: { ORBYN_FAKE_CHECKOUT: project },
  });
  for (const name of ["claude", "codex"])
    mkdirSync(join(service.dataDir, "..", name), { recursive: true });
  await libraryReady(service);
  const added = await service.api<{ id: string }>("POST", "/api/projects/add", {
    path: project,
  });
  projectId = added.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  await service.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "off",
  });
});

test.afterAll(async () => {
  await service?.stop();
  if (root) rmSync(root, { recursive: true, force: true });
  if (originalTmpdir === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = originalTmpdir;
});

interface Started {
  task: string;
  crew: string;
}

/** A lead thread that calls `crew_start` with a worker brief whose check passes, and the task it started. */
async function startWorker(
  outcome: string,
  file: string,
  /** False when the brief's marker is not the task's name (the one card of a new crew is the task). */
  titled = true,
): Promise<Started> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  const call = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: file, mode: "write" }],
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
          params: { run: "exit 0" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
  };
  await service.api("POST", `/api/threads/${thread.id}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (
          await service.api<{ last_run_state: string | null }>(
            "GET",
            `/api/threads/${thread.id}`,
          )
        ).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");
  const board = await service.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(thread.id)}`);
  const cards = board.columns.flatMap((column) => column.cards);
  const card = titled
    ? cards.find((one) => one.name === outcome)
    : cards.length === 1
      ? cards[0]
      : undefined;
  expect(card, "the task this lead started is on its board").toBeTruthy();
  return { task: card!.id, crew: thread.id };
}

const run = (task: string) =>
  service.api<FlowRunPage>("GET", `/api/crew/flow/tasks/${task}/run`);
const needsYou = () => service.api<NeedsYouList>("GET", "/api/crew/needs-you");
const review = () =>
  service.api<AutopilotReviewQueue>(
    "GET",
    "/api/crew/autopilot/review?limit=50&offset=0",
  );
const dashboard = (page: Page) =>
  page
    .evaluate(() => -new Date().getTimezoneOffset())
    .then((offset) =>
      service.api<CrewDashboard>(
        "GET",
        `/api/crew/dashboard?project=${encodeURIComponent(projectId)}&days=60&utc_offset_minutes=${offset}`,
      ),
    );
/** Saves the page as a PNG in the folder `ORBYN_E2E_SHOTS` names, when it is set. */
async function shot(page: Page, name: string) {
  const dir = process.env.ORBYN_E2E_SHOTS;
  if (dir) await page.screenshot({ path: join(dir, `${name}.png`) });
}
const askCard = (page: Page) =>
  page.getByRole("region", { name: "Question from the agent" });
const bar = (page: Page) =>
  page.getByRole("status").filter({ hasText: "Runs on its own" });
const crewCount = (page: Page) => page.locator(".fv-nav-count");
const pending = (thread: string) =>
  service.api<QuestionRequest[]>(
    "GET",
    `/api/questions?thread_id=${encodeURIComponent(thread)}&state=pending`,
  );

/** The one item the field holds once the worker has asked. */
async function asked(): Promise<NeedsYouList["items"][number]> {
  await expect
    .poll(async () => (await needsYou()).items.length, { timeout: 90_000 })
    .toBe(1);
  return (await needsYou()).items[0]!;
}

const OUTCOME = `Write ask-a.txt, commit it and report it. [crew-ask:${ASKED}] [crew-worker:ask-a.txt:the file is committed]`;

test("a worker's question is one item every reader draws, and answering it clears it and continues the worker", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  expect((await needsYou()).items).toEqual([]);

  const started = await startWorker(OUTCOME, "ask-a.txt");
  const item = await asked();

  // The field: one item of the task, with the worker's own words, answered rather than dismissed, opening the worker's thread.
  expect([item.kind, item.id, item.dismissible]).toEqual([
    "task_needs_person",
    started.task,
    false,
  ]);
  expect(item.question).toBe(ASKED);
  expect(item.reason).toBe(ASKED);
  expect(item.question_hidden).toBe(false);
  expect(item.thread_id).toBeTruthy();
  expect(item.thread_id).not.toBe(started.crew);
  expectTitled(item, OUTCOME);
  // The worker is still running: nothing but the item says it waits.
  expect((await run(started.task)).state).toBe("running");
  const questions = await pending(item.thread_id!);
  expect(questions).toHaveLength(1);

  // The Inbox: the existing question row, with the worker's text and Open thread, and the sidebar's count.
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: PAGE_READY });
  await expect(rows.first()).toHaveAttribute("data-kind", "questions");
  await expect(rows.first()).toContainText("Asked you a question");
  await expect(rows.first()).toContainText(ASKED);
  await expectNoRawId(rows, item);
  await expect(rows.first().getByRole("button")).toHaveText(["Open thread"]);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  // Crew Activity lists the running task, its detail drawer opens, and the Review queue and dashboard reads carry the wait.
  await page.goto(`${service.page}#/crew/activity`);
  const activityRow = page
    .getByRole("list", { name: "Crew activity" })
    .getByRole("listitem")
    .filter({ hasText: OUTCOME });
  await expect(activityRow).toBeVisible({ timeout: PAGE_READY });
  await page.goto(`${service.page}#/crew/activity?task=${started.task}`);
  await expect(
    page.getByRole("dialog", { name: OUTCOME }),
  ).toBeVisible({ timeout: PAGE_READY });
  expect((await review()).waiting_elsewhere).toEqual([
    { kind: "task_needs_person", count: 1 },
  ]);
  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "task_needs_person", count: 1 },
  ]);

  // Open thread from the Inbox row lands on the worker's thread, where the question card stands in place of the bar.
  await page.goto(`${service.page}#/crew/inbox`);
  await rows.first().getByRole("button", { name: "Open thread" }).click();
  await expect
    .poll(() => decodeURIComponent(new URL(page.url()).hash))
    .toContain(item.thread_id!);
  await expect(askCard(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page)).toContainText("The agent asks");
  await expect(askCard(page)).not.toContainText("more");
  await expect(askCard(page).locator(".question p")).toHaveText(ASKED);
  await expect(
    askCard(page).getByRole("button", { name: /Yes/ }),
  ).toBeVisible();
  await expect(askCard(page).getByRole("button", { name: /No/ })).toBeVisible();
  await expect(askCard(page).getByPlaceholder("Other answer")).toBeVisible();
  await expect(askCard(page).getByText("Attach a file")).toBeVisible();
  await expect(bar(page)).toHaveCount(0);
  await shot(page, "worker-question-pending");

  // Answer from the worker's thread with an option: the card goes, the bar returns and the worker goes on.
  await askCard(page).getByRole("button", { name: /Yes/ }).click();
  await askCard(page).getByRole("button", { name: "Submit answers" }).click();
  await expect(bar(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page)).toHaveCount(0);
  await shot(page, "worker-question-answered");
  expect(await pending(item.thread_id!)).toEqual([]);
  // The thread stops saying it waits on the person once the worker runs again.
  await expect(bar(page)).not.toContainText("Waiting for you", {
    timeout: PAGE_READY,
  });
  await expect(page.getByText("Waiting for you")).toHaveCount(0);
  await shot(page, "worker-question-answered-settled");

  // The field is empty at once, the worker goes on, commits, reports and its check passes.
  await expect
    .poll(async () => (await needsYou()).items, { timeout: 30_000 })
    .toEqual([]);
  await expect
    .poll(async () => (await run(started.task)).state, { timeout: 90_000 })
    .toBe("passed");
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(page.getByText("No pending requests", { exact: true })).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await review()).waiting_elsewhere).toEqual([]);
  expect((await dashboard(page)).live.needs_you).toEqual([]);
});

test("a typed answer from the worker's own thread clears the item and the worker goes on", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  const started = await startWorker(
    `Write ask-b.txt, commit it and report it. [crew-ask:${ASKED}] [crew-worker:ask-b.txt:the file is committed]`,
    "ask-b.txt",
  );
  const item = await asked();
  await page.goto(
    `${service.page}#/threads/${encodeURIComponent(item.thread_id!)}`,
  );
  await expect(askCard(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page).locator(".question p")).toHaveText(ASKED);
  await expect(bar(page)).toHaveCount(0);
  // A 640 px window (the small layout) keeps the whole card inside the window.
  await page.setViewportSize({ width: 640, height: 900 });
  await expect(askCard(page)).toBeVisible();
  const box = await askCard(page).boundingBox();
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(640);
  await shot(page, "worker-question-narrow");
  await page.setViewportSize(WINDOW);
  // Submit waits for an answer; a typed one is enough.
  const submit = askCard(page).getByRole("button", { name: "Submit answers" });
  await expect(submit).toBeDisabled();
  await askCard(page).getByPlaceholder("Other answer").fill("Both, next first");
  await expect(submit).toBeEnabled();
  await submit.click();
  await expect(bar(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page)).toHaveCount(0);
  await expect
    .poll(async () => (await needsYou()).items, { timeout: 30_000 })
    .toEqual([]);
  await expect
    .poll(async () => (await run(started.task)).state, { timeout: 90_000 })
    .toBe("passed");
  // Writers commit in isolated worktrees. Inspect this task's verified commit, even
  // when another worker already used the same subject and main has not moved.
  const { commit } = await run(started.task);
  expect(commit).toMatch(/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/);
  expect(git(project, "show", "-s", "--format=%s", commit!)).toBe("crew worker: the file is committed");
  expect(git(project, "show", `${commit}:ask-b.txt`)).toContain(`Orbyn-Task: ${started.task}, round 1`);
});

test("a question the service hid is one line and a masked answer box, never any of its text", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  const started = await startWorker(
    `Write ask-e.txt, commit it and report it. [crew-ask:Is it fine to use {ghp-token} for the deploy?] [crew-worker:ask-e.txt:the file is committed]`,
    "ask-e.txt",
    false,
  );
  const item = await asked();
  expect(item.question_hidden).toBe(true);
  expect(item.question).toBeNull();
  await page.goto(`${service.page}#/crew/inbox`);
  const row = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem")
    .first();
  await expect(row).toContainText("The worker is waiting for your answer.", {
    timeout: PAGE_READY,
  });
  await row.getByRole("button", { name: "Open thread" }).click();
  await expect(askCard(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page).locator(".question p")).toHaveText(HIDDEN_LINE);
  await expect(askCard(page)).not.toContainText("ghp_");
  await expect(askCard(page)).not.toContainText("deploy");
  await expect(askCard(page).locator("button[data-option]")).toHaveCount(0);
  await expect(askCard(page).getByText("Attach a file")).toHaveCount(0);
  const box = askCard(page).getByPlaceholder("Answer, not stored");
  await expect(box).toHaveAttribute("type", "password");
  await shot(page, "worker-question-secret");
  await box.fill("sk-typed-by-the-person");
  await askCard(page).getByRole("button", { name: "Submit answers" }).click();
  await expect(bar(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page)).toHaveCount(0);
  await expect
    .poll(async () => (await needsYou()).items, { timeout: 30_000 })
    .toEqual([]);
  await expect
    .poll(async () => (await run(started.task)).state, { timeout: 90_000 })
    .toBe("passed");
});

test("cancelling the task clears the item and the worker's question is closed", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  const started = await startWorker(
    `Write ask-c.txt, commit it and report it. [crew-ask:${ASKED}] [crew-worker:ask-c.txt:the file is committed]`,
    "ask-c.txt",
  );
  const item = await asked();
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(
    page.getByRole("list", { name: "Needs you" }).getByRole("listitem"),
  ).toHaveCount(1, { timeout: PAGE_READY });

  await service.api("POST", `/api/crew/tasks/${started.task}/cancel`, {
    reason: "not needed",
  });
  await expect
    .poll(async () => (await run(started.task)).state, { timeout: 60_000 })
    .toBe("cancelled");
  expect((await needsYou()).items).toEqual([]);
  expect(await pending(item.thread_id!)).toEqual([]);
  await page.reload();
  await expect(page.getByText("No pending requests", { exact: true })).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await review()).waiting_elsewhere).toEqual([]);
  // The worker's thread has no card left: the read-only bar is back.
  await page.goto(
    `${service.page}#/threads/${encodeURIComponent(item.thread_id!)}`,
  );
  await expect(bar(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(askCard(page)).toHaveCount(0);
});

test("a worker's hostile question text is drawn as plain text, never as markup", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  const started = await startWorker(
    `Write ask-d.txt, commit it and report it. [crew-ask:${HOSTILE}] [crew-worker:ask-d.txt:the file is committed]`,
    "ask-d.txt",
  );
  const item = await asked();
  expect(item.question).toBe(HOSTILE_SENT);
  await page.goto(`${service.page}#/crew/inbox`);
  const row = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem")
    .first();
  await expect(row).toContainText(HOSTILE_SENT, { timeout: PAGE_READY });
  await expect(row.locator("img")).toHaveCount(0);
  await page.goto(`${service.page}#/crew/activity?task=${started.task}`);
  const drawer = page.getByRole("dialog");
  await expect(drawer).toBeVisible({ timeout: PAGE_READY });
  await expect(drawer).toContainText("Write ask-d.txt", { timeout: PAGE_READY });
  await expect(drawer.locator("img")).toHaveCount(0);
  // Close the worker's question so the next spec starts clean.
  await service.api("POST", `/api/crew/tasks/${started.task}/cancel`, {
    reason: "done",
  });
  await expect
    .poll(async () => (await needsYou()).items, { timeout: 60_000 })
    .toEqual([]);
});
