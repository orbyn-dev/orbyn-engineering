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
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import {
  createForge,
  forgeTip,
  setForgeMergeStyle,
  type ForgeStandIn,
} from "./crew-forge-stand-in";
import { expectNoRawId, expectTitled } from "./needs-you-title";
import { libraryReady, startService, type Service } from "./service";

/**
 * KC3 (M23): a merge a worker landed that waits for the person's review at once (`merge_waiting`), with no later push by a person
 * and without the watch. `crew-needs-you-merge.spec.ts` raises that item only by a person's commit that breaks the repository's
 * check and the person's `watch` operation; this spec raises it from the merge itself. Crew workers run only on macOS, so it runs
 * on a Mac and skips everywhere else.
 *
 * WHAT THE STAND-IN DOES, AND WHAT THE SERVICE DOES. The worker is the fake Claude and the forge is `crew-forge-stand-in.ts`, set
 * to squash: the service checks the candidate merged onto the forge's branch, publishes the branch, opens the pull request, reads
 * the required check and asks for a merge commit, and this forge answers with one squashed commit (a repository that allows only
 * squash merges). The service itself compares what landed with what it checked (the same tree, but not the checked parents),
 * records the merge with the reason "the actual forge merge differs from the checked combined state" and so the merge waits for the
 * person's review. Nothing is written to the store from here, nobody pushes to the forge after the merge and the `watch`
 * operation is never called.
 *
 * Covered: the field's item (`merge_waiting`, its title, not dismissible), the Inbox's one Merges row, the sidebar's Crew count,
 * the Taskboard's Needs you column, the Review queue's own list, the dashboard's row; the person's Looks good ends the wait on every
 * reader.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const MERGE_WORDS = "A merge needs your decision.";
const MERGE_ROW_WORDS = "The merge waits for you";
const DIFFERS =
  "the actual forge merge differs from the checked combined state";
const OUTCOME =
  "Write docs/note.md, commit it and report it. [crew-worker:docs/note.md:the note is committed]";

let root: string;
let project: string;
let service: Service;
let forge: ForgeStandIn;
let projectId: string;
let leadThread: string;
let task: string;
let mergeCommit: string;
const originalTmpdir = process.env.TMPDIR;

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin", "Crew workers run on macOS only.");

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

test.beforeAll(async () => {
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-m23-landed-"));
  project = join(root, "project");
  mkdirSync(join(project, ".orbyn"), { recursive: true });
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "base.txt"), "base\n");
  writeFileSync(
    join(project, ".orbyn/crew.json"),
    JSON.stringify({ checks: [{ run: "test ! -f broken.flag" }] }),
  );
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");
  forge = createForge(root, project);
  setForgeMergeStyle(forge, "squash");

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
  for (const name of ["claude", "codex"])
    mkdirSync(join(service.dataDir, "..", name), { recursive: true });
  await libraryReady(service);
  const added = await service.api<{ id: string }>("POST", "/api/projects/add", {
    path: project,
  });
  projectId = added.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  // Autopilot On: a low-risk docs change is not held at the gate and the person does not release it, so no act of theirs reviews it.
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
const crewCount = (page: Page) => page.locator(".fv-nav-count");
const rightNow = (page: Page) => page.getByRole("group", { name: "Right now" });
const inboxRows = (page: Page) =>
  page.getByRole("list", { name: "Needs you" }).getByRole("listitem");

test("a merge a worker landed that the forge made differently waits for review at once, with no push and no watch", async () => {
  test.setTimeout(240_000);
  const call = {
    brief: {
      kind: "implement",
      outcome: OUTCOME,
      inputs: [],
      files: [{ path: "docs/note.md", mode: "write" }],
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
          params: { run: "true" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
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
  task = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === OUTCOME)!.id;
  expect(task, "the task this lead started is on its board").toBeTruthy();
  await expect
    .poll(
      async () =>
        (
          await service.api<{ state: string }>(
            "GET",
            `/api/crew/flow/tasks/${task}/run`,
          )
        ).state,
      { timeout: 90_000 },
    )
    .toBe("passed");

  const before = forgeTip(forge);
  await service.api("POST", `/api/crew/tasks/${task}/merge`, {
    operation: "queue",
    branch: "main",
  });
  expect((await needsYou()).items).toEqual([]);
  const outcomes = await service.api<unknown[]>(
    "POST",
    `/api/crew/tasks/${task}/merge`,
    { operation: "process", branch: "main" },
  );
  expect(JSON.stringify(outcomes)).toContain("merged");

  // It landed through the service's own lane as ONE commit (the forge squashed), and no one else touched the forge.
  mergeCommit = forgeTip(forge);
  expect(mergeCommit).not.toBe(before);
  expect(
    git(forge.bare, "rev-list", "--parents", "-n", "1", mergeCommit).split(" "),
  ).toHaveLength(2);
  expect(
    git(forge.bare, "log", "--format=%an", "main").split("\n"),
  ).not.toContain("Person");
  expect(readFileSync(forge.log, "utf8")).toMatch(/^pr merge \d+ /m);

  // At once, with nothing else done: the field holds the merge as a wait.
  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "merge_waiting",
    task,
    false,
    MERGE_WORDS,
  ]);
  expectTitled(item, OUTCOME);
  const queue = await review();
  expect(queue.items).toHaveLength(1);
  expect(queue.items[0]!.task_id).toBe(task);
  expect(queue.items[0]!.merge_commit).toBe(mergeCommit);
  expect(queue.items[0]!.needs_person).toBe(DIFFERS);
  expect(queue.waiting_elsewhere ?? []).toEqual([]);
});

test("that merge is one Inbox row, one sidebar count, one board card and one dashboard row", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  const item = (await needsYou()).items[0]!;

  await page.goto(`${service.page}#/crew/inbox`);
  const mergeRow = inboxRows(page).and(page.locator('[data-kind="merge"]'));
  await expect(inboxRows(page)).toHaveCount(1, { timeout: PAGE_READY });
  await expect(mergeRow).toHaveCount(1);
  await expect(mergeRow).toContainText(MERGE_ROW_WORDS);
  await expect(mergeRow).toContainText(
    OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(inboxRows(page), item);
  await expect(mergeRow.getByRole("button")).toHaveText([
    "Open in the Review queue",
  ]);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  await page.goto(`${service.page}#/crew/board`);
  const column = page.getByRole("region", { name: /^Needs you, 1/ });
  const card = column.locator(`[data-task="${task}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card).toContainText(MERGE_ROW_WORDS);

  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveCount(0);

  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "merge_waiting", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  await expect(rightNow(page).locator('[data-tile="Needs you"]')).toContainText(
    "A merge that waits",
    { timeout: PAGE_READY },
  );
});

test("the person's Looks good ends the wait on every reader", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  await service.api("POST", `/api/crew/autopilot/review/${task}/looks-good`, {
    merge_commit: mergeCommit,
  });
  expect((await needsYou()).items).toEqual([]);
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await review()).items).toEqual([]);
  expect((await dashboard(page)).live.needs_you).toEqual([]);
});
