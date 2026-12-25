import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import {
  bootCrewWorkerProject,
  crewCount,
  crewDashboard,
  crewNeedsYou,
  crewReviewQueue,
  crewTaskRun,
  git,
  startCrewWorkerTask,
  type CrewWorkerHarness,
} from "./crew/needsYouHarness";
import {
  createForge,
  forgeTip,
  setForgeMergeStyle,
  type ForgeStandIn,
} from "./crew-forge-stand-in";
import { expectNoRawId, expectTitled } from "./needs-you-title";
import type { Service } from "./service";

/**
 * KC3 (M23): a merge a worker landed that waits for the person's review at once (`merge_waiting`), with no later push by a person
 * and without the watch. `crew-needs-you-merge.spec.ts` raises that item only by a person's commit that breaks the repository's
 * check and the person's `watch` operation; this spec raises it from the merge itself. Crew workers run on macOS and Linux,
 * so it runs where confinement exists and skips on Windows and other platforms.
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
 * Activity's detail drawer, the Review queue's own list, and the dashboard's live row; the person's Looks good ends the wait
 * on every reader.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const MERGE_WORDS = "A merge needs your decision.";
const MERGE_ROW_WORDS = "The merge waits for you";
const DIFFERS =
  "the actual forge merge differs from the checked combined state";
const OUTCOME =
  "Write docs/note.md, commit it and report it. [crew-worker:docs/note.md:the note is committed]";

let harness: CrewWorkerHarness | undefined;
let service: Service;
let forge: ForgeStandIn;
let projectId: string;
let leadThread: string;
let task: string;
let mergeCommit: string;

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin" && process.platform !== "linux", "Crew workers run on macOS and Linux only (Windows and other platforms refuse them).");

test.beforeAll(async () => {
  // Autopilot On: a low-risk docs change is not held at the gate and the person does not release it, so no act of theirs reviews it.
  harness = await bootCrewWorkerProject({
    prefix: "orbyn-m23-landed-",
    autopilotMode: "on",
    setupRepo(tempRoot, project) {
      mkdirSync(join(project, ".orbyn"), { recursive: true });
      writeFileSync(join(project, "base.txt"), "base\n");
      writeFileSync(join(project, ".orbyn/crew.json"), JSON.stringify({ checks: [{ run: "test ! -f broken.flag" }] }));
      git(project, "add", ".");
      git(project, "commit", "-q", "-m", "base");
      forge = createForge(tempRoot, project);
      setForgeMergeStyle(forge, "squash");
    },
    serviceOptions: () => ({
      path: [forge.bin],
      env: { GIT_SSH_COMMAND: forge.ssh, ORBYN_CREW_REQUIRED_CHECKS: '["ci"]' },
    }),
  });
  ({ service, projectId } = harness);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  leadThread = thread.id;
});

test.afterAll(async () => {
  await harness?.stop();
  harness = undefined;
});

const needsYou = () => crewNeedsYou(service);
const review = () => crewReviewQueue(service);
const dashboard = (page: Page) => crewDashboard(service, projectId, page);
const inboxRows = (page: Page) =>
  page.getByRole("list", { name: "Needs you" }).getByRole("listitem");

test("a merge a worker landed that the forge made differently waits for review at once, with no push and no watch", async () => {
  test.setTimeout(240_000);
  ({ task } = await startCrewWorkerTask(service, projectId, {
    outcome: OUTCOME,
    file: "docs/note.md",
    leadThread,
    checks: [{ id: "chk-ok", kind: "command", params: { run: "true" }, proves: "The command exits 0." }],
  }));
  await expect
    .poll(async () => (await crewTaskRun(service, task)).state, { timeout: 90_000 })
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

test("that merge is one Inbox row, one sidebar count, one Activity drawer and one dashboard read", async ({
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
  await expect(mergeRow.getByRole("button")).toHaveText(["Open in Activity"]);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  await mergeRow.getByRole("button", { name: "Open in Activity" }).click();
  await expect
    .poll(() => decodeURIComponent(new URL(page.url()).hash))
    .toBe(`#/crew/activity?filter=reviewer&task=${task}&project=${projectId}`);
  await expect(
    page.locator('section[aria-label="Reviewer ledger"]'),
  ).toBeVisible({ timeout: PAGE_READY });
  const drawer = page.getByRole("dialog", { name: OUTCOME });
  await expect(drawer).toBeVisible({ timeout: PAGE_READY });
  await expect(
    drawer.getByText("Waiting on you", { exact: true }).first(),
  ).toBeVisible();

  expect((await dashboard(page)).live.needs_you).toEqual([
    { kind: "merge_waiting", count: 1 },
  ]);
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
    page.getByText("No pending requests", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await review()).items).toEqual([]);
  expect((await dashboard(page)).live.needs_you).toEqual([]);
});
