import { expect, test, type Page } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { CrewDashboard } from "../../src/generated/CrewDashboard";
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import { expectNoRawId, expectTitled } from "./needs-you-title";
import { startProject, type Service } from "./service";

/**
 * KC3 (M23), the one needs-you field read by its four readers, against the real service and a real browser.
 *
 * ONE REAL WAIT. Crew workers run only on macOS, so no worker starts here. The one wait a lead can still make on this box is a
 * task that could not start: a lead thread (the fake engine) calls `crew_start` with a brief that pins an engine the machine does
 * not have, the service stores the task, routes nowhere and leaves it `needs_person`. That is a real `could_not_start` item of
 * `GET /api/crew/needs-you` (dismissible, with the task's own refusal sentence), not a seeded row.
 *
 * Covered, while that item waits: the field lists it once, with its sentence and `dismissible`; the Taskboard's Needs you column
 * draws the card with the same sentence; the Inbox lists one row and the sidebar's Crew count says 1; the Review queue read says
 * `waiting_elsewhere` is `could_not_start` 1 and the Review tab draws "1 more waits for you in the Inbox"; the dashboard read
 * carries it in `live.needs_you` and its Right now row draws "A task that could not start" 1. Then one dismissal through
 * the Inbox row's own Dismiss button (it asks `POST /api/crew/needs-you/dismiss`) and one reload per screen: the field is empty, the column says nothing waits, the Inbox is
 * empty and the sidebar count is gone, the Review line is gone, the dashboard's row reads zero, and the card sits on the Stopped
 * rail with the refusal sentence while the task is still `needs_person` (nothing behind the item was touched).
 *
 * Not covered, honestly: a worker stopped by a trip wire or a budget (`tripwire_stop`, the #1913 stop sentences), a task a worker
 * ran, a merge a worker made (`merge_waiting`, `merge_gate_waiting`) and the Map's words all need a real worker, which is macOS
 * only; the narrow-panel redraw and the Idle word are not built; a notification is not raised here.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;

let service: Service;
let projectId: string;
let task: string;

test.describe.configure({ mode: "serial" });

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({
    crewPreview: true,
    fakeEngines: true,
  }));
});

test.afterAll(async () => {
  await service?.stop();
});

/** Has a lead call `crew_start` with a brief that pins an engine this machine does not have, and returns the task's id. */
async function unstartableTask(): Promise<string> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  const call = {
    brief: {
      kind: "implement",
      outcome: "Write note.txt and commit it.",
      inputs: [],
      files: [{ path: "note.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The note is committed."],
      budget: { turns: 5, minutes: 10 },
      engine: { id: "ghost", assigned_by: "lead" },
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
  const crews = await service.api<{ crews: { id: string }[] }>(
    "GET",
    "/api/crew/flow/crews",
  );
  expect(crews.crews).toHaveLength(1);
  const board = await service.api<{
    columns: { cards: { id: string; could_not_start: boolean }[] }[];
  }>(
    "GET",
    `/api/crew/flow/board?crew=${encodeURIComponent(crews.crews[0]!.id)}`,
  );
  const cards = board.columns.flatMap((column) => column.cards);
  expect(cards).toHaveLength(1);
  expect(cards[0]!.could_not_start).toBe(true);
  return cards[0]!.id;
}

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

test("one could-not-start task is the one item every reader draws", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await page.setViewportSize(WINDOW);
  task = await unstartableTask();

  // The field: one dismissible item with the task's own sentence.
  const list = await needsYou();
  expect(list.items).toHaveLength(1);
  const item = list.items[0]!;
  expect([item.kind, item.id, item.dismissible]).toEqual([
    "could_not_start",
    task,
    true,
  ]);
  expectTitled(item, "Write note.txt and commit it.");
  const sentence = item.reason ?? "";
  expect(sentence.length).toBeGreaterThan(0);

  // The Taskboard's Needs you column reads it.
  await page.goto(`${service.page}#/crew/board`);
  const column = page.getByRole("region", { name: /^Needs you, 1/ });
  const card = column.locator(`[data-task="${task}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card.getByText("Could not start")).toBeVisible();
  await expect(card).toContainText(sentence);

  // The Inbox draws one row and the sidebar's Crew count says the same number.
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout: PAGE_READY });
  await expect(rows.first()).toContainText(sentence);
  await expect(rows.first()).toContainText("Write note.txt and commit it.");
  await expectNoRawId(rows, item);
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  // The Review queue's own read names the wait it does not answer, and the tab says so.
  const queue = await review();
  expect(queue.items).toEqual([]);
  expect(queue.waiting_elsewhere).toEqual([
    { kind: "could_not_start", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveText(
    /^1 more waits for you in the Inbox/,
    { timeout: PAGE_READY },
  );

  // The dashboard's live row carries it and its Right now row draws it.
  const history = await dashboard(page);
  expect(history.live.needs_you).toEqual([
    { kind: "could_not_start", count: 1 },
  ]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  const live = page.getByRole("group", { name: "Right now" });
  await expect(live).toBeVisible({ timeout: PAGE_READY });
  const tile = live.locator('[data-tile="Needs you"]');
  await expect(tile).toContainText("A task that could not start");
  // The tile's own total, apart from the per-kind count beside the kind's name.
  await expect(tile.locator(".cx-t10b")).toHaveText("1");
  await expect(tile).not.toContainText("Nothing waits for you.");
});

test("one dismissal clears every reader on one reload, and touches nothing behind the item", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await page.setViewportSize(WINDOW);

  // The Inbox's own Dismiss on the row asks the service: the field, the Inbox and the sidebar count clear together.
  await page.goto(`${service.page}#/crew/inbox`);
  const row = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(row).toHaveCount(1, { timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );
  await row.getByRole("button", { name: /^Dismiss/ }).click();
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await needsYou()).items).toEqual([]);

  // The service took it, not this browser: nothing was kept in local storage.
  expect(
    await page.evaluate(() =>
      window.localStorage.getItem("orbyn.needsyou.dismissedStops"),
    ),
  ).toBeNull();

  // Inbox and sidebar: empty together after one load.
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(crewCount(page)).toHaveCount(0);

  // Review queue: the read and the tab's line.
  expect((await review()).waiting_elsewhere ?? []).toEqual([]);
  await page.goto(`${service.page}#/crew/review`);
  await expect(page.getByText("Nothing to review")).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(page.getByTestId("waiting-elsewhere")).toHaveCount(0);

  // Dashboard: the live row reads zero.
  expect((await dashboard(page)).live.needs_you).toEqual([]);
  await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
  const tile = page
    .getByRole("group", { name: "Right now" })
    .locator('[data-tile="Needs you"]');
  await expect(tile).toContainText("Nothing waits for you.", {
    timeout: PAGE_READY,
  });
  await expect(tile.locator(".cx-t10b")).toHaveText("0");

  // Board: the card leaves Needs you and sits on the Stopped rail with its own sentence; the task itself is untouched.
  await page.goto(`${service.page}#/crew/board`);
  await expect(
    page.getByText(
      "Nothing waits for you. The Inbox, the Review queue and the sidebar say the same.",
    ),
  ).toBeVisible({ timeout: PAGE_READY });
  const stopped = page.getByRole("region", { name: /^Stopped · Cancelled, 1/ });
  await stopped.getByRole("button", { name: /Stopped · Cancelled/ }).click();
  await expect(stopped.locator(`[data-task="${task}"]`)).toContainText(
    "Could not start",
  );
  expect(
    (
      await service.api<{ state: string }>(
        "GET",
        `/api/crew/flow/tasks/${task}/run`,
      )
    ).state,
  ).toBe("needs_person");

  // A dismissed wait is not announced to a window either.
  const claimed = await service.api<unknown>(
    "POST",
    "/api/crew/needs-you/notify",
    { items: [{ kind: "could_not_start", id: task }] },
  );
  expect(JSON.stringify(claimed)).not.toContain(task);
});
