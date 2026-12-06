import { execFileSync } from "node:child_process";
import {
  chmodSync,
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
import type { FlowMap } from "../../src/generated/FlowMap";
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import { expectNoRawId, expectTitled } from "./needs-you-title";
import { libraryReady, startService, type Service } from "./service";

/**
 * KC3 (M23), the parts that need a Crew worker, against the real service and a real browser. A worker runs only on macOS
 * (anywhere else the core refuses one before it starts), so this spec runs on a Mac and skips everywhere else; the sibling
 * `crew-needs-you.spec.ts` covers the one wait a Linux box can raise.
 *
 * THE WORKER IS THE FAKE CLAUDE, THE REST IS THE SERVICE. A lead thread (the fake Codex) calls `crew_start`; the fake Claude is
 * the worker: it writes and commits one file in the project and reports it with `crew_report` (`[crew-worker:<file>:<summary>]`
 * in the brief's outcome, see `crates/orbynd/src/bin/orbyn_fake_engine/crew_worker.rs`). The service itself restricts the worker,
 * verifies its check, settles and stops the task, and answers every read. Nothing is written to the store from here.
 *
 * Covered:
 * - A worker stopped for its budget (`tripwire_stop`, "The task used up its budget, so the worker stopped."): the field, the
 *   Taskboard's Needs you column, the Review queue's `waiting_elsewhere` and its line, the dashboard's Right now row, and the
 *   Map's own words; Inbox UI dismissal clears them (keeping `localStorage` `null`) and the crew reads Idle. The Inbox draws one row for it and the sidebar's
 *   Crew count says 1 (#2698); its dismissal clears both (#2704).
 * - The Map's Working word and its why line ("Checks running") while a worker's check runs, with the summary counts and the
 *   board's and dashboard's own reads of the same work.
 * - A merge held at the gate (`merge_gate_waiting`, Autopilot Off): a passed worker task queued through the person's route, a
 *   forge-shaped origin with stand-in `gh` and SSH programs, and the person's release that drops the item.
 * - A worker stopped for repeated check failure (`repeated_failure`, "The same check kept failing, so the worker stopped."):
 *   the field, Board Needs you, Inbox + sidebar count 1, Review `waiting_elsewhere`, Dashboard Right now, Inbox UI dismissal
 *   (with `localStorage` staying `null`) clearing all readers, and the `Stopped · Cancelled` rail showing the sentence.
 * - A task stopped by the lead (`lead_stopped`, "The lead stopped this task."): `crew_stop` while `verifying`, verifying
 *   `GET /api/crew/needs-you` and Inbox stay empty, and the `Stopped · Cancelled` rail renders the sentence.
 * - A task no check can decide (`task_needs_person`, "No check this version can run decided the task, so a person decides."):
 *   the field with its sentence typed `checks_undecided`, the Inbox's one "Needs your decision" row with Open thread and no Dismiss, the sidebar's
 *   count, the board card, the Review line, the dashboard row, and a refused dismissal.
 *
 * Not covered, honestly (see docs/parity.md M23):
 * - A worker stopped by a trip wire (`too_many_denials`, `injection_suspected`). The service stops a task for these only on a
 *   request the worker's engine sends to its approval tool, and the fake engine's one approval request is a fixed `ls`, which
 *   neither a hard rule nor the injection scan refuses, so no run here can trip one.
 * - A merge that landed and waits for the review (`merge_waiting`) is raised by `crew-needs-you-merge.spec.ts` (a person's
 *   push and the watch) and `crew-needs-you-merge-landed.spec.ts` (the forge's own result, no push), over a forge stand-in that
 *   can create, read and merge a pull request; the stand-in `gh` here answers only the queue's one read of the branch tip.
 * - A worker's own question. No tool lets a worker ask the person: `crew_ask` goes to a crew member and `crew_report` reports
 *   work, so nothing but the service puts a task in `needs_person`. The last test raises the item kind a question uses
 *   (`task_needs_person`) with the service's own sentence for a task no check could decide, and says so.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const BUDGET_WORDS = "The task used up its budget, so the worker stopped.";
const REPEATED_WORDS = "The same check kept failing, so the worker stopped.";
const LEAD_STOPPED_WORDS = "The lead stopped this task.";
const BOARD_EMPTY_NEEDS_YOU =
  "Nothing waits for you. The Inbox, the Review queue and the sidebar say the same.";
const DISMISSED_STOPS_KEY = "orbyn.needsyou.dismissedStops";
const GATE_WORDS = "A merge waits for your release.";

let root: string;
let project: string;
let service: Service;
let projectId: string;
const originalTmpdir = process.env.TMPDIR;

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin", "Crew workers run on macOS only.");

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

const script = (path: string, body: string) => {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, body);
  chmodSync(path, 0o755);
};

test.beforeAll(async () => {
  // A worker is restricted to paths that resolve without a link, and macOS reaches the temp folder through /var, a link to
  // /private/var. The service's own data folders come from this one, so it is named without the link.
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-m23-mac-"));
  project = join(root, "project");
  mkdirSync(project);
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "base.txt"), "base\n");
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");

  // A forge-shaped origin, for the merge queue: a bare repository the queue fetches from over a stand-in SSH program, and a
  // `gh` that answers the one read the queue makes (the tip of the branch).
  const bare = join(root, "remote.git");
  git(root, "init", "-q", "--bare", "-b", "main", bare);
  git(project, "push", "-q", bare, "main:main");
  git(project, "remote", "add", "origin", "git@github.com:o/r.git");
  // The project has fetched origin's main, as a clone has: the router reads the default branch from it.
  git(project, "update-ref", "refs/remotes/origin/main", "main");
  git(
    project,
    "symbolic-ref",
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
  );
  const tip = join(root, "gh-tip");
  writeFileSync(tip, git(project, "rev-parse", "main"));
  script(
    join(root, "bin/gh"),
    `#!/bin/sh
case "$1 $2" in
  "api repos/o/r/commits/main") printf '{"sha":"%s"}\\n' "$(cat '${tip}')" ;;
  *) echo "gh stand-in: no answer for $*" >&2; exit 1 ;;
esac
`,
  );
  script(
    join(root, "ssh-bin/ssh"),
    `#!/bin/sh\nexec git upload-pack '${bare}'\n`,
  );

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    path: [join(root, "bin")],
    env: {
      ORBYN_FAKE_CHECKOUT: project,
      GIT_SSH_COMMAND: join(root, "ssh-bin/ssh"),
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
  // Autopilot Off: nothing merges or queues on its own, and a queued merge waits for the person.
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

/** A lead thread that calls `crew_start` with a worker brief, and the task it started. */
async function startWorker(
  outcome: string,
  file: string,
  run: string | null,
  turns: number,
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
      budget: { turns, minutes: 10 },
      // Codex workers are refused; the fake Claude lists `default`, not the router's worker word.
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      // `null`: the key's one check is a kind this version does not run, so nothing decides the task and a person does.
      checks: [
        run === null
          ? {
              id: "chk-scan",
              kind: "licence_scan",
              params: {},
              proves: "The licences are allowed.",
            }
          : {
              id: "chk-ok",
              kind: "command",
              params: { run },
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
  // The crew is the lead thread's; its board has the task this call started.
  const board = await service.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(thread.id)}`);
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === outcome);
  expect(card, "the task this lead started is on its board").toBeTruthy();
  return { task: card!.id, crew: thread.id };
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
const flowMap = (crew: string) =>
  service.api<FlowMap>(
    "GET",
    `/api/crew/flow/map?crew=${encodeURIComponent(crew)}`,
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
const crewCount = (page: Page) => page.locator(".fv-nav-count");
const rightNow = (page: Page) => page.getByRole("group", { name: "Right now" });

/** The Map's row for one worker, found by the words of its brief. */
const mapRow = (page: Page, outcome: string) =>
  page.getByRole("list", { name: "Crew" }).locator("button", {
    hasText: outcome,
  });

/** Dismisses the single Inbox row via UI, asserts the service call + null localStorage, and verifies Inbox + sidebar clear together. */
async function dismissInInbox(page: Page, kind: string, id: string) {
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: PAGE_READY });
  const dismissRequest = page.waitForRequest(
    (req) =>
      req.method() === "POST" &&
      new URL(req.url()).pathname === "/api/crew/needs-you/dismiss",
  );
  const dismissResponse = page.waitForResponse(
    (res) =>
      res.request().method() === "POST" &&
      new URL(res.url()).pathname === "/api/crew/needs-you/dismiss",
  );
  await rows.first().getByRole("button", { name: /^Dismiss/ }).click();
  const req = await dismissRequest;
  const res = await dismissResponse;
  expect(req.postDataJSON()).toEqual({ kind, id });
  expect(res.status()).toBe(200);
  expect(await res.json()).toEqual({ dismissed: true });
  expect(
    await page.evaluate(
      (key) => window.localStorage.getItem(key),
      DISMISSED_STOPS_KEY,
    ),
  ).toBeNull();
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await needsYou()).items).toEqual([]);
}

const BUDGET_OUTCOME =
  "Write note.txt, commit it and report it. [crew-worker:note.txt:the note is committed]";
let budgetTask: string;
let budgetCrew: string;

test("a worker stopped for its budget is one item the board, the review line, the dashboard and the Map read", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // One turn and a check that fails: the worker reports once, the check fails, and the service stops the task for its budget.
  ({ task: budgetTask, crew: budgetCrew } = await startWorker(
    BUDGET_OUTCOME,
    "note.txt",
    "exit 1",
    1,
  ));
  await expect
    .poll(async () => (await run(budgetTask)).state, { timeout: 90_000 })
    .toBe("stopped");

  // The field: one dismissible `tripwire_stop` with the service's own sentence.
  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "tripwire_stop",
    budgetTask,
    true,
    BUDGET_WORDS,
  ]);
  expectTitled(item, BUDGET_OUTCOME);

  // The Taskboard's Needs you column draws the card with the same sentence, not on the Stopped rail.
  await page.goto(`${service.page}#/crew/board`);
  const column = page.getByRole("region", { name: /^Needs you, 1/ });
  const card = column.locator(`[data-task="${budgetTask}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card).toContainText(BUDGET_WORDS);

  // The Review queue's own read names the wait it does not answer, and the tab says so.
  expect((await review()).waiting_elsewhere).toEqual([
    { kind: "tripwire_stop", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveText(
    /^1 more waits for you in the Inbox/,
    { timeout: PAGE_READY },
  );

  // The dashboard's live row carries it and draws it.
  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "tripwire_stop", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  const tile = rightNow(page).locator('[data-tile="Needs you"]');
  await expect(tile).toContainText("A task stopped by a trip wire", {
    timeout: PAGE_READY,
  });
  await expect(tile).not.toContainText("Nothing waits for you.");

  // The Map: the worker keeps its own word, Stopped, and the crew is not Idle while the field names a wait for it.
  expect((await flowMap(budgetCrew)).idle).toBe(false);
  await page.goto(`${service.page}#/crew/map`);
  await expect(page.getByTestId("map-summary")).toHaveText(
    "1 worker · 0 working · 0 need you",
    { timeout: PAGE_READY },
  );
  await expect(mapRow(page, BUDGET_OUTCOME)).toContainText("Stopped");
  await expect(page.locator(".mp-idle")).toHaveCount(0);
});

/** #2698: the Inbox's row and the sidebar's Crew count come from the same field, so a budget stop (no ledger row) is one row and a count of 1. */
test("a worker stopped for its budget is one row in the Inbox and one in the sidebar's Crew count", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: 10_000 });
  await expect(rows.first()).toContainText(BUDGET_WORDS);
  await expect(rows.first()).toContainText(
    BUDGET_OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(rows, (await needsYou()).items[0]!);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );
});

test("one dismissal clears the board, the review line and the dashboard, leaves the card on the Stopped rail and the crew Idle", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await page.setViewportSize(WINDOW);

  // The Inbox row and the sidebar's count clear together with the service's dismissal (#2704), not localStorage.
  await dismissInInbox(page, "tripwire_stop", budgetTask);

  expect((await review()).waiting_elsewhere ?? []).toEqual([]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByText("Nothing to review")).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(page.getByTestId("waiting-elsewhere")).toHaveCount(0);

  expect((await dashboard(page)).live.needs_you).toEqual([]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  await expect(rightNow(page).locator('[data-tile="Needs you"]')).toContainText(
    "Nothing waits for you.",
    { timeout: PAGE_READY },
  );

  // The card leaves Needs you and sits on the Stopped rail; the task itself is untouched.
  await page.goto(`${service.page}#/crew/board`);
  await expect(page.getByText(BOARD_EMPTY_NEEDS_YOU)).toBeVisible({
    timeout: PAGE_READY,
  });
  const rail = page.getByRole("region", { name: /^Stopped · Cancelled/ });
  await rail.getByRole("button", { name: /^Stopped · Cancelled/ }).click();
  const stopped = rail.locator(`[data-task="${budgetTask}"]`);
  await expect(stopped).toBeVisible();
  await expect(stopped).toContainText(BUDGET_WORDS);
  expect((await run(budgetTask)).state).toBe("stopped");

  // Nothing waits and nothing works: the service says the crew is Idle and the Map draws the word.
  expect((await flowMap(budgetCrew)).idle).toBe(true);
  await page.goto(`${service.page}#/crew/map`);
  await expect(page.getByTestId("map-summary")).toHaveText(
    "1 worker · 0 working · 0 need you · Idle",
    { timeout: PAGE_READY },
  );
  await expect(page.locator(".mp-idle")).toHaveCount(1);

  // A dismissed wait is not announced to a window either.
  const claimed = await service.api<unknown>(
    "POST",
    "/api/crew/needs-you/notify",
    { items: [{ kind: "tripwire_stop", id: budgetTask }] },
  );
  expect(JSON.stringify(claimed)).not.toContain(budgetTask);
});

const SLOW_OUTCOME =
  "Write slow.txt, commit it and report it. [crew-worker:slow.txt:the slow note is committed]";
let slowTask: string;
let slowCrew: string;

test("the Map says Working with its why line while a worker's check runs, and the board and dashboard read the same work", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // The worker reports at once; its one check then takes a while, which is live work the service owns.
  ({ task: slowTask, crew: slowCrew } = await startWorker(
    SLOW_OUTCOME,
    "slow.txt",
    "sleep 40",
    10,
  ));
  await expect
    .poll(
      async () =>
        (await flowMap(slowCrew)).nodes.find((node) => node.task === slowTask)
          ?.working,
      { timeout: 60_000 },
    )
    .toBe("verifying");
  const map = await flowMap(slowCrew);
  expect(map.idle).toBe(false);

  await page.goto(`${service.page}#/crew/map`);
  await expect(page.getByTestId("map-summary")).toHaveText(
    "1 worker · 1 working · 0 need you",
    { timeout: PAGE_READY },
  );
  const row = mapRow(page, SLOW_OUTCOME);
  await expect(row.getByText("Working", { exact: true })).toBeVisible();
  await expect(row.getByText("Checks running")).toBeVisible();
  await expect(row.getByText("Verifying", { exact: true })).toHaveCount(0);
  await expect(page.locator(".mp-idle")).toHaveCount(0);

  // The board's Working line and the dashboard's Working tile read the same function.
  await page.goto(`${service.page}#/crew/board`);
  const card = page.locator(`[data-task="${slowTask}"]`);
  await expect(card).toContainText("Working · checks running", {
    timeout: PAGE_READY,
  });
  const live = (await dashboard(page)).live;
  expect(live.working).toEqual([{ why: "verifying", count: 1 }]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  const working = rightNow(page).locator('[data-tile="Working"]');
  await expect(working).toBeVisible({ timeout: PAGE_READY });
  await expect(working).not.toContainText("Nothing is running.");

  // When the check ends the task passes, the worker's word is its task's, and the crew is not working.
  await expect
    .poll(async () => (await run(slowTask)).state, { timeout: 90_000 })
    .toBe("passed");
  await page.goto(`${service.page}#/crew/map`);
  await expect(mapRow(page, SLOW_OUTCOME)).toContainText("Passed", {
    timeout: PAGE_READY,
  });
  await expect(page.getByTestId("map-summary")).toContainText(
    "1 worker · 0 working",
  );
});

test("a passed worker's merge held at the gate is one item the field, the Inbox, the sidebar, the review line and the dashboard read, and the release drops it", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // The person queues the passed task (Autopilot Off): the queue holds it for a release.
  const queued = await service.api<{ queued: boolean }>(
    "POST",
    `/api/crew/tasks/${slowTask}/merge`,
    { operation: "queue", branch: "main" },
  );
  expect(queued.queued).toBe(true);

  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "merge_gate_waiting",
    slowTask,
    false,
    GATE_WORDS,
  ]);
  expectTitled(item, SLOW_OUTCOME);

  // The Inbox draws one row, and the sidebar's Crew count says the same number.
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: PAGE_READY });
  await expect(rows.first()).toContainText(GATE_WORDS);
  await expect(rows.first()).toContainText(
    SLOW_OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(rows, item);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  // The Review queue's read names the wait it does not answer, and the tab says so.
  expect((await review()).waiting_elsewhere).toEqual([
    { kind: "merge_gate_waiting", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveText(
    /^1 more waits for you in the Inbox/,
    { timeout: PAGE_READY },
  );

  // The dashboard's live row draws it.
  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "merge_gate_waiting", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  const tile = rightNow(page).locator('[data-tile="Needs you"]');
  await expect(tile).toContainText("A merge to release", {
    timeout: PAGE_READY,
  });

  // Answered by the person's release, not dismissed: the item leaves every reader on one load.
  const released = await service.api<{ released: boolean }>(
    "POST",
    `/api/crew/tasks/${slowTask}/merge`,
    { operation: "release", branch: "main" },
  );
  expect(released.released).toBe(true);
  expect((await needsYou()).items).toEqual([]);
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await review()).waiting_elsewhere ?? []).toEqual([]);
  expect((await dashboard(page)).live.needs_you).toEqual([]);
});

const REPEATED_OUTCOME =
  "Write repeated.txt, commit it and report it. [crew-worker:repeated.txt:the repeated note is committed]";

test("a worker stopped for repeated check failure (`repeated_failure`) is one item across the board, review, dashboard, Inbox and sidebar, and Inbox dismissal clears all readers", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  expect((await needsYou()).items).toEqual([]);

  const { task: repeatedTask, crew: repeatedCrew } = await startWorker(
    REPEATED_OUTCOME,
    "repeated.txt",
    "exit 1",
    10,
  );
  await expect
    .poll(async () => (await run(repeatedTask)).state, { timeout: 90_000 })
    .toBe("stopped");

  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "tripwire_stop",
    repeatedTask,
    true,
    REPEATED_WORDS,
  ]);
  expectTitled(item, REPEATED_OUTCOME);

  await page.goto(`${service.page}#/crew/board`);
  const column = page.getByRole("region", { name: /^Needs you, 1/ });
  const card = column.locator(`[data-task="${repeatedTask}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card).toContainText(REPEATED_WORDS);
  await expect(
    page
      .getByRole("region", { name: /^Stopped · Cancelled/ })
      .locator(`[data-task="${repeatedTask}"]`),
  ).toHaveCount(0);

  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: PAGE_READY });
  await expect(rows.first()).toContainText(REPEATED_WORDS);
  await expect(rows.first()).toContainText(
    REPEATED_OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(rows, item);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  expect((await review()).waiting_elsewhere).toEqual([
    { kind: "tripwire_stop", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveText(
    /^1 more waits for you in the Inbox/,
    { timeout: PAGE_READY },
  );

  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "tripwire_stop", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  const tile = rightNow(page).locator('[data-tile="Needs you"]');
  await expect(tile).toContainText("A task stopped by a trip wire", {
    timeout: PAGE_READY,
  });
  await expect(tile).not.toContainText("Nothing waits for you.");

  await dismissInInbox(page, "tripwire_stop", repeatedTask);

  expect((await review()).waiting_elsewhere ?? []).toEqual([]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByText("Nothing to review")).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(page.getByTestId("waiting-elsewhere")).toHaveCount(0);

  expect((await dashboard(page)).live.needs_you).toEqual([]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  await expect(rightNow(page).locator('[data-tile="Needs you"]')).toContainText(
    "Nothing waits for you.",
    { timeout: PAGE_READY },
  );

  await page.goto(`${service.page}#/crew/board`);
  await expect(page.getByText(BOARD_EMPTY_NEEDS_YOU)).toBeVisible({
    timeout: PAGE_READY,
  });
  const rail = page.getByRole("region", { name: /^Stopped · Cancelled/ });
  await rail.getByRole("button", { name: /^Stopped · Cancelled/ }).click();
  const stopped = rail.locator(`[data-task="${repeatedTask}"]`);
  await expect(stopped).toBeVisible();
  await expect(stopped).toContainText(REPEATED_WORDS);
  expect((await run(repeatedTask)).state).toBe("stopped");
  expect((await flowMap(repeatedCrew)).idle).toBe(true);
});

const LEAD_STOP_OUTCOME =
  "Write lead-stop.txt, commit it and report it. [crew-worker:lead-stop.txt:the lead stop note is committed]";

test("a task stopped by the lead (`lead_stopped`) stays out of Needs you and renders its sentence on the Board Stopped rail", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  expect((await needsYou()).items).toEqual([]);

  // Hold verification open so the task stays deterministically active (`verifying`) until the lead calls `crew_stop`.
  const { task: leadStopTask, crew: leadStopCrew } = await startWorker(
    LEAD_STOP_OUTCOME,
    "lead-stop.txt",
    "sleep 30",
    10,
  );
  await expect
    .poll(async () => (await run(leadStopTask)).state, { timeout: 60_000 })
    .toBe("verifying");
  expect((await needsYou()).items).toEqual([]);

  await service.api("POST", `/api/threads/${leadStopCrew}/runs`, {
    prompt: `[mcp-call:crew_stop]${JSON.stringify({ task: leadStopTask })}[/mcp-call]`,
  });
  await expect
    .poll(async () => (await run(leadStopTask)).state, { timeout: 30_000 })
    .toBe("stopped");

  expect((await needsYou()).items).toEqual([]);
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);

  await page.goto(`${service.page}#/crew/board`);
  await expect(page.getByText(BOARD_EMPTY_NEEDS_YOU)).toBeVisible({
    timeout: PAGE_READY,
  });
  const rail = page.getByRole("region", { name: /^Stopped · Cancelled/ });
  await rail.getByRole("button", { name: /^Stopped · Cancelled/ }).click();
  const stopped = rail.locator(`[data-task="${leadStopTask}"]`);
  await expect(stopped).toBeVisible();
  await expect(stopped).toContainText(LEAD_STOPPED_WORDS);
  expect((await needsYou()).items).toEqual([]);
});

const UNDECIDED_OUTCOME =
  "Write undecided.txt, commit it and report it. [crew-worker:undecided.txt:the file is committed]";
const UNDECIDED_WORDS =
  "No check this version can run decided the task, so a person decides.";

test("a task no check can decide waits for a person (`task_needs_person`): the field, the Inbox's question row, the sidebar, the board and the dashboard read it", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  expect((await needsYou()).items).toEqual([]);

  // The worker finishes and reports; the service's verifier can run nothing the key names, so it hands the task to the person
  // with its own sentence. This is the one way the service puts a task that is neither a refusal nor a manual check in
  // `needs_person`: no tool lets a worker ask the person a question of its own.
  const started = await startWorker(
    UNDECIDED_OUTCOME,
    "undecided.txt",
    null,
    10,
  );
  await expect
    .poll(async () => (await run(started.task)).state, { timeout: 90_000 })
    .toBe("needs_person");

  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "task_needs_person",
    started.task,
    false,
    UNDECIDED_WORDS,
  ]);
  expect(item.question).toBe(UNDECIDED_WORDS);
  expect(item.checks_undecided).toBe(true);
  expect(item.question_hidden).toBe(false);
  expect(item.thread_id).toBe(started.crew);
  expectTitled(item, UNDECIDED_OUTCOME);

  // The Inbox draws one row with the service's sentence and one action, which opens the lead thread and writes nothing.
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: PAGE_READY });
  await expect(rows.first()).toHaveAttribute("data-kind", "questions");
  await expect(rows.first()).toContainText(UNDECIDED_WORDS);
  await expect(rows.first()).toContainText("Needs your decision");
  await expect(rows.first()).not.toContainText("Asked you a question");
  await expect(rows.first()).toContainText(
    UNDECIDED_OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(rows, item);
  await expect(rows.first().getByRole("button")).toHaveText(["Open thread"]);
  await expect(
    rows.first().getByRole("button", { name: /Dismiss/ }),
  ).toHaveCount(0);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  // The Taskboard's Needs you column holds the card, the Review queue's line names the wait it does not answer, and the
  // dashboard draws it.
  await page.goto(`${service.page}#/crew/board`);
  const card = page
    .getByRole("region", { name: /^Needs you, 1/ })
    .locator(`[data-task="${started.task}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card).toContainText(UNDECIDED_WORDS);
  expect((await review()).waiting_elsewhere).toEqual([
    { kind: "task_needs_person", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveText(
    /^1 more waits for you in the Inbox/,
    { timeout: PAGE_READY },
  );
  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "task_needs_person", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  await expect(rightNow(page).locator('[data-tile="Needs you"]')).toContainText(
    "asked",
    { timeout: PAGE_READY, ignoreCase: true },
  );

  // Open thread lands on the lead's thread; the row has no dismissal and nothing was written.
  await page.goto(`${service.page}#/crew/inbox`);
  await rows.first().getByRole("button", { name: "Open thread" }).click();
  await expect
    .poll(() => decodeURIComponent(new URL(page.url()).hash))
    .toContain(started.crew);
  expect((await needsYou()).items.map((one) => one.id)).toEqual([started.task]);
  // A wait that is not dismissible refuses a dismissal, so nothing here hides it.
  await expect(
    service.api("POST", "/api/crew/needs-you/dismiss", {
      kind: "task_needs_person",
      id: started.task,
    }),
  ).rejects.toThrow();
  expect((await needsYou()).items).toHaveLength(1);
});
