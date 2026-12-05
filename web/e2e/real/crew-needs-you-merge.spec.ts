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
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { CrewDashboard } from "../../src/generated/CrewDashboard";
import type { FlowMap } from "../../src/generated/FlowMap";
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import {
  createForge,
  forgeTip,
  pushPersonCommit,
  type ForgeStandIn,
} from "./crew-forge-stand-in";
import { expectNoRawId, expectTitled } from "./needs-you-title";
import { libraryReady, startService, type Service } from "./service";

/**
 * KC3 (M23), the two waits `crew-needs-you-mac.spec.ts` leaves out, against the real service and a real browser. Crew workers
 * run only on macOS, so this spec runs on a Mac and skips everywhere else.
 *
 * THE WORKER IS THE FAKE CLAUDE, THE FORGE IS A STAND-IN, THE REST IS THE SERVICE. A lead thread (the fake Codex) calls
 * `crew_start`; the fake Claude is the worker (`[crew-worker:<file>:<summary>]` in the brief's outcome). The forge is
 * `crew-forge-stand-in.ts`: a bare repository, a `gh` that creates, reads and merges a pull request for real in that repository,
 * and an SSH program for the service's fetch and push. The service restricts and verifies the worker, queues the merge through its
 * person route, publishes the branch, opens the pull request, reads the required check, asks for the merge, records the landed
 * merge and runs its own watch on main. Nothing is written to the store from here.
 *
 * Covered:
 * - A merge that landed and waits for the person's review (`merge_waiting`). The forge watch sets it only when the repository's
 *   checks fail on the forge's branch: a person pushes a commit that breaks the check (a commit the Crew did not make, so the
 *   watch asks and does not revert), and the person's `watch` operation runs the watch. The item is in the field, the Inbox,
 *   the sidebar count, the Taskboard, the dashboard and the Review queue's own list. The Review queue's `waiting_elsewhere`
 *   does not carry it, by design: that queue answers a landed merge itself. The Inbox draws it as one row.
 * - A worker waiting on a check only the person can make (a `manual` check): the task is `needs_person`, the field names it
 *   (`manual_check`), the Map draws the "Needs you" word on that worker's row and the summary counts it. The Inbox draws one
 *   row for it (the task's name, "Task <id>", the service's sentence, one "Open the check" button and no Dismiss), the sidebar's
 *   Crew count includes it, and "Open the check" lands on the task's page.
 * - The wait ends: the person's "Looks good" drops the merge wait and the person's pass of the check drops the worker's, from
 *   every reader on one load.
 *
 * Not covered, honestly (see docs/parity.md M23):
 * - A merge the person released. A merge a person releases is reviewed by that act (`looks_good` when it lands), so only an
 *   unreleased merge waits for review afterwards; this spec uses Autopilot On and a docs-only change, which is low risk, owes no
 *   review lane and is not held at the gate.
 * - A Crew merge that is itself the certain culprit. The service checks the candidate merged onto the forge's branch with the
 *   repository's checks before it publishes, so a worker's own change cannot break them; the break here comes from the person's
 *   commit after the merge.
 * - The Map's "Needs you" word for a merge wait. The Map draws the task's state word and the merge's task is `passed`, so it
 *   keeps "Passed"; the word and the "need you" count come from a worker's own wait.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const CHECK = "test ! -f broken.flag";
const MERGE_WORDS = "A merge needs your decision.";
const MERGE_ROW_WORDS = "The merge waits for you";

let root: string;
let project: string;
let service: Service;
let forge: ForgeStandIn;
let projectId: string;
let leadThread: string;
const originalTmpdir = process.env.TMPDIR;

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin", "Crew workers run on macOS only.");

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

test.beforeAll(async () => {
  // A worker is restricted to paths that resolve without a link, and macOS reaches the temp folder through /var, a link to
  // /private/var. The service's own data folders come from this one, so it is named without the link.
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-m23-merge-"));
  project = join(root, "project");
  mkdirSync(join(project, ".orbyn"), { recursive: true });
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "base.txt"), "base\n");
  // The repository's own check, read by the merge's combined-state run and by the watch on main.
  writeFileSync(
    join(project, ".orbyn/crew.json"),
    JSON.stringify({ checks: [{ run: CHECK }] }),
  );
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");
  forge = createForge(root, project);

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    path: [forge.bin],
    env: {
      ORBYN_FAKE_CHECKOUT: project,
      GIT_SSH_COMMAND: forge.ssh,
      ORBYN_CREW_REQUIRED_CHECKS: '["ci"]',
    },
  });
  // The service's engine config folders. A worker is restricted against them, so they must exist; the harness only names them.
  for (const name of ["claude", "codex"])
    mkdirSync(join(service.dataDir, "..", name), { recursive: true });
  await libraryReady(service);
  const added = await service.api<{ id: string }>("POST", "/api/projects/add", {
    path: project,
  });
  projectId = added.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  // Autopilot On: a low-risk merge (docs only, small) is not held at the gate and is not reviewed by a person's release, so once it
  // lands it waits for the person's review, which is the wait this spec reads.
  await service.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "on",
  });
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  leadThread = thread.id;
});

test.afterAll(async () => {
  await service?.stop();
  if (root) rmSync(root, { recursive: true, force: true });
  if (originalTmpdir === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = originalTmpdir;
});

interface Check {
  id: string;
  kind: "command" | "manual";
  params: Record<string, string>;
  proves: string;
}

/** The lead thread calls `crew_start` with a worker brief, and the task it started. */
async function startWorker(
  outcome: string,
  file: string,
  checks: Check[],
): Promise<string> {
  const call = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: file, mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The note is committed."],
      budget: { turns: 10, minutes: 10 },
      // Codex workers are refused; the fake Claude lists `default`, not the router's worker word.
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: { checks, protected_paths: [] },
  };
  await service.api("POST", `/api/threads/${leadThread}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (
          await service.api<{ last_run_state: string | null }>(
            "GET",
            `/api/threads/${leadThread}`,
          )
        ).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");
  const board = await service.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(leadThread)}`);
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === outcome);
  expect(card, "the task this lead started is on its board").toBeTruthy();
  return card!.id;
}

const run = (task: string) =>
  service.api<{ state: string; commit: string | null }>(
    "GET",
    `/api/crew/flow/tasks/${task}/run`,
  );
const needsYou = () => service.api<NeedsYouList>("GET", "/api/crew/needs-you");
const review = () =>
  service.api<AutopilotReviewQueue>(
    "GET",
    "/api/crew/autopilot/review?limit=50&offset=0",
  );
const flowMap = () =>
  service.api<FlowMap>(
    "GET",
    `/api/crew/flow/map?crew=${encodeURIComponent(leadThread)}`,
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
const mergeOp = (task: string, operation: string) =>
  service.api<unknown>("POST", `/api/crew/tasks/${task}/merge`, {
    operation,
    branch: "main",
  });
const crewCount = (page: Page) => page.locator(".fv-nav-count");
const rightNow = (page: Page) => page.getByRole("group", { name: "Right now" });
const inboxRows = (page: Page) =>
  page.getByRole("list", { name: "Needs you" }).getByRole("listitem");

/** The Map's row for one worker, found by the words of its brief. */
const mapRow = (page: Page, outcome: string) =>
  page.getByRole("list", { name: "Crew" }).locator("button", {
    hasText: outcome,
  });

const MERGE_OUTCOME =
  "Write docs/note.md, commit it and report it. [crew-worker:docs/note.md:the note is committed]";
const ASK_OUTCOME =
  "Write look.txt, commit it and report it. [crew-worker:look.txt:the look is committed]";
let mergeTask: string;
let askTask: string;

test("a worker's merge lands through the forge and, while main is healthy, waits for nothing", async () => {
  test.setTimeout(240_000);

  mergeTask = await startWorker(MERGE_OUTCOME, "docs/note.md", [
    {
      id: "chk-ok",
      kind: "command",
      params: { run: "true" },
      proves: "The command exits 0.",
    },
  ]);
  await expect
    .poll(async () => (await run(mergeTask)).state, { timeout: 90_000 })
    .toBe("passed");

  // The person queues it; then the service's own lane publishes the branch, opens the pull request, reads the required check and
  // asks the forge to merge.
  const before = forgeTip(forge);
  expect(
    (
      await service.api<{ queued: boolean }>(
        "POST",
        `/api/crew/tasks/${mergeTask}/merge`,
        { operation: "queue", branch: "main" },
      )
    ).queued,
  ).toBe(true);
  expect((await needsYou()).items).toEqual([]);
  const outcomes = (await mergeOp(mergeTask, "process")) as unknown[];
  expect(JSON.stringify(outcomes)).toContain("merged");

  // It landed on the forge as a merge commit of the worker's commit, through `gh pr create` and `gh pr merge`.
  const merged = forgeTip(forge);
  expect(merged).not.toBe(before);
  expect(
    git(forge.bare, "rev-list", "--parents", "-n", "1", merged).split(" "),
  ).toHaveLength(3);
  const calls = readFileSync(forge.log, "utf8");
  expect(calls).toMatch(/^pr create /m);
  expect(calls).toMatch(/^pr merge \d+ --merge /m);

  // The service's own watch ran after the merge and found main healthy: nothing waits.
  expect((await needsYou()).items).toEqual([]);
  const queue = await review();
  expect(queue.items).toHaveLength(1);
  expect(queue.items[0]!.needs_person ?? null).toBeNull();
  expect(queue.items[0]!.watch).toBe("green");
});

test("a landed merge whose branch then fails the repository's check is one item the field, the Inbox, the sidebar, the board, the Review queue and the dashboard read", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // A person pushes a commit that breaks the repository's check, then the person's own `watch` operation runs the forge watch.
  pushPersonCommit(
    forge,
    join(root, "person"),
    "broken.flag",
    "broken\n",
    "a later commit by a person",
  );
  await mergeOp(mergeTask, "watch");

  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "merge_waiting",
    mergeTask,
    false,
    MERGE_WORDS,
  ]);
  // The merge record keeps no pull request title, so the task's own title names the wait.
  expectTitled(item, MERGE_OUTCOME);

  // The Inbox draws the field's row: one Merges row with the field's own line and one action, which opens the Review queue.
  await page.goto(`${service.page}#/crew/inbox`);
  const mergeRow = inboxRows(page).and(page.locator('[data-kind="merge"]'));
  await expect(mergeRow).toHaveCount(1, { timeout: PAGE_READY });
  await expect(mergeRow).toContainText(MERGE_ROW_WORDS);
  await expect(mergeRow).toContainText(
    MERGE_OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(inboxRows(page), item);
  await expect(mergeRow.getByRole("button")).toHaveText([
    "Open in the Review queue",
  ]);

  // The Taskboard's Needs you column holds the passed task's card, with the field's own words.
  await page.goto(`${service.page}#/crew/board`);
  const column = page.getByRole("region", { name: /^Needs you, 1/ });
  const card = column.locator(`[data-task="${mergeTask}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card).toContainText(MERGE_ROW_WORDS);

  // The Review queue answers this wait itself: its own list carries the merge and the break, and `waiting_elsewhere` leaves it out.
  const queue = await review();
  expect(queue.items).toHaveLength(1);
  expect(queue.items[0]!.task_id).toBe(mergeTask);
  expect(queue.items[0]!.watch).toBe("broken");
  expect(queue.items[0]!.needs_person).toBeTruthy();
  expect(queue.waiting_elsewhere ?? []).toEqual([]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveCount(0);

  // The dashboard's live row names the kind and draws its words.
  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "merge_waiting", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  await expect(rightNow(page).locator('[data-tile="Needs you"]')).toContainText(
    "A merge that waits",
    { timeout: PAGE_READY },
  );

  // The Map keeps the merge's task word: Passed. A merge wait is not a worker state.
  await page.goto(`${service.page}#/crew/map`);
  await expect(mapRow(page, MERGE_OUTCOME)).toContainText("Passed", {
    timeout: PAGE_READY,
  });
  await expect(page.getByTestId("map-summary")).toHaveText(
    "1 worker · 0 working · 0 need you",
  );
});

/** #2705: the field names the wait once, and the Review queue's own read of the same merge draws no second Inbox row, so the count says 1. */
test("one landed merge that waits is one row in the Inbox and one in the sidebar's Crew count", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(inboxRows(page)).toHaveCount(1, { timeout: 10_000 });
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );
});

test("a worker waiting on a check only the person can make is the Map's Needs you word and counts in its summary", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  askTask = await startWorker(ASK_OUTCOME, "look.txt", [
    {
      id: "chk-ok",
      kind: "command",
      params: { run: "true" },
      proves: "The command exits 0.",
    },
    {
      id: "chk-look",
      kind: "manual",
      params: { name: "The page looks right" },
      proves: "A person looked at it.",
    },
  ]);
  await expect
    .poll(async () => (await run(askTask)).state, { timeout: 90_000 })
    .toBe("needs_person");

  // The field now holds both waits: the merge that landed and the worker's check.
  const list = await needsYou();
  expect(list.items.map((item) => [item.kind, item.id]).sort()).toEqual(
    [
      ["manual_check", askTask],
      ["merge_waiting", mergeTask],
    ].sort(),
  );

  // The Map's read says the same before the page draws it: the task's state is the word, and the crew is not idle.
  const map = await flowMap();
  expect(map.nodes.find((node) => node.task === askTask)?.state).toBe(
    "needs_person",
  );
  expect(map.idle).toBe(false);
  await page.goto(`${service.page}#/crew/map`);
  await expect(page.getByTestId("map-summary")).toHaveText(
    "2 workers · 0 working · 1 needs you",
    { timeout: PAGE_READY },
  );
  const row = mapRow(page, ASK_OUTCOME);
  await expect(row).toContainText("Needs you");
  await expect(row.getByText("Working", { exact: true })).toHaveCount(0);
  await expect(mapRow(page, MERGE_OUTCOME)).toContainText("Passed");
  await expect(page.locator(".mp-idle")).toHaveCount(0);

  // The Inbox draws the check as one row beside the merge's, and the sidebar's Crew count says both.
  const check = list.items.find((item) => item.kind === "manual_check")!;
  expectTitled(check, ASK_OUTCOME);
  expectTitled(
    list.items.find((item) => item.kind === "merge_waiting")!,
    MERGE_OUTCOME,
  );
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(inboxRows(page)).toHaveCount(2, { timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "2 things wait for you",
  );
  const checkRow = inboxRows(page).and(
    page.locator('[data-kind="manual_check"]'),
  );
  await expect(checkRow).toHaveCount(1);
  await expect(checkRow).toContainText(check.name ?? "");
  await expect(checkRow).toContainText(
    ASK_OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(checkRow, check);
  await expect(checkRow).toContainText(
    check.reason?.trim() || "A check only a person can make is waiting.",
  );
  await expect(checkRow.getByRole("button")).toHaveCount(1);
  await expect(
    checkRow.getByRole("button", { name: /^Open the check/ }),
  ).toBeVisible();
  await expect(checkRow.getByRole("button", { name: /Dismiss/ })).toHaveCount(
    0,
  );
  await checkRow.getByRole("button", { name: /^Open the check/ }).click();
  await expect
    .poll(() => decodeURIComponent(new URL(page.url()).hash))
    .toBe(`#/crew/flow/task/${askTask}`);
  // It wrote nothing: the check still waits.
  expect((await needsYou()).items.map((item) => item.kind).sort()).toEqual([
    "manual_check",
    "merge_waiting",
  ]);

  // The dashboard's live row carries both kinds.
  expect((await dashboard(page)).live.needs_you).toEqual(
    expect.arrayContaining([
      { kind: "merge_waiting", count: 1 },
      { kind: "manual_check", count: 1 },
    ]),
  );
});

test("the person's answers end both waits, and every reader drops them on one load", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // The person makes the check: the worker's task carries on and passes.
  await service.api(
    "POST",
    `/api/crew/tasks/${askTask}/checks/chk-look/decide`,
    {
      decision: "pass",
    },
  );
  await expect
    .poll(async () => (await run(askTask)).state, { timeout: 90_000 })
    .toBe("passed");
  expect((await needsYou()).items.map((item) => item.kind)).toEqual([
    "merge_waiting",
  ]);
  await page.goto(`${service.page}#/crew/map`);
  await expect(page.getByTestId("map-summary")).toHaveText(
    "2 workers · 0 working · 0 need you",
    { timeout: PAGE_READY },
  );
  await expect(mapRow(page, ASK_OUTCOME)).toContainText("Passed");

  // The person reviews the merge: Looks good ends the wait.
  const queue = await review();
  await service.api(
    "POST",
    `/api/crew/autopilot/review/${mergeTask}/looks-good`,
    { merge_commit: queue.items[0]!.merge_commit },
  );
  expect((await needsYou()).items).toEqual([]);

  await page.goto(`${service.page}#/crew/inbox`);
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await review()).items).toEqual([]);
  expect((await dashboard(page)).live.needs_you).toEqual([]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  await expect(rightNow(page).locator('[data-tile="Needs you"]')).toContainText(
    "Nothing waits for you.",
    { timeout: PAGE_READY },
  );
  await page.goto(`${service.page}#/crew/board`);
  await expect(
    page.getByText(
      "Nothing waits for you. The Inbox, the Review queue and the sidebar say the same.",
    ),
  ).toBeVisible({ timeout: PAGE_READY });
});
