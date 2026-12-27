import { expect, test, type Page } from "@playwright/test";
import { renameSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { acquireForgeLock } from "./forge-lock.mjs";
import { readForgeState } from "./forge-state";
import { startProject, type Service } from "./service";
import { noHorizontalOverflow } from "../support/layout";

/**
 * F68: the Issues page states a browser had not observed, against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in
 * `gh` (no real GitHub: the connection names the `o/r` scope the stand-in answers for).
 *
 * Covered: the list's loading state while the real `GET /api/issues` is held at the browser and then continued (never
 * fulfilled), including the 400 ms skeleton and its replacement by the real rows; the empty unfiltered list with its copy
 * and the shell-dependent New issue control, and the separate no-match block for a filter that matches nothing; a real error state with
 * its Retry, on the detail read, whose `GET /api/issues/item` really rejects (502) while the stand-in cannot answer and
 * succeeds on Retry once the stand-in is restored; the detail's no-thread state (the Linked threads card's empty line and
 * one Start a thread action and a separate Link control, with no header chip); and the page at 390x844, where the rows collapse to the phone grid,
 * labels and assignees stack under the title, the column headings and desktop tracker and Sort controls are gone, Filters opens as a modal sheet carrying the
 * tracker, the detail stacks its two columns and both views have no horizontal page overflow.
 *
 * The list's own `Can’t reach GitHub` block comes from a 200 `IssueList`, not a rejected read: `crates/orbyn-core/src/
 * issues/mod.rs` turns a `gh issue list` failure into a 200 with the tracker in `failed`, and `IssuesPage.tsx` draws
 * `Unreachable` only when the list read itself rejects (`read.status === "error"`). The last list test drives that
 * failure for real and asserts the 200 + `failed` answer and the failed block the page draws for it.
 */

test.setTimeout(45_000);

const WINDOW = { width: 1500, height: 1000 };
const PHONE = { width: 390, height: 844 };

const rows = (page: Page) => page.locator(".iss-rows > li");
const search = (page: Page) => page.getByRole("search").getByRole("searchbox", { name: "Search issues" });

async function expectNewIssueControl(page: Page) {
  // This browser has no desktop bridge. Only the dev preview can send a Person key.
  const create = page.getByRole("button", { name: "New issue", exact: true });
  if (process.env.ORBYN_E2E_BUILT_UI === "0") await expect(create).toBeVisible();
  else await expect(create).toHaveCount(0);
}

test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
});

test.describe("with the stand-in's issues", () => {
  let service: Service;

  test.beforeAll(async () => {
    ({ service } = await startProject({ forge: true, issues: true }));
    await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  });
  test.afterAll(() => service.stop());

  test("a held list answer shows the loading state, and the real rows replace it", async ({ page }) => {
    const status = page.getByRole("region", { name: "Issues list", exact: true }).getByRole("status");
    // The one list read is held at the browser, then continued unchanged to the real service: no invented answer.
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    await page.route(/\/api\/issues\?/, async (route) => {
      if (new URL(route.request().url()).pathname === "/api/issues") {
        await held;
      }
      await route.continue();
    });
    try {
      await page.goto(`${service.page}#/issues`);
      await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
      // Before the answer lands the page says Loading, marks the table busy and keeps the queue filter available; the skeleton waits 400 ms.
      await expect(page.locator(".iss-table")).toHaveAttribute("aria-busy", "true");
      await expect(status.filter({ hasText: /^Loading$/ })).toBeVisible();
      await expect(search(page)).toBeVisible();
      await expect(search(page)).toHaveAttribute("placeholder", "Filter…");
      await expect(page.locator(".iss-head")).toBeHidden();
      await expect(page.locator(".iss-skel > li")).toHaveCount(6);
      await expect(rows(page)).toHaveCount(0);
    } finally {
      release();
    }
    // The real answer replaces the state: both open issues, no skeleton, no busy table and an Updated line.
    await expect(rows(page)).toHaveCount(2, { timeout: 20_000 });
    await expect(rows(page).filter({ hasText: "Retry the queue" })).toContainText("#7 · GitHub · opened by grace");
    await expect(page.locator(".iss-skel")).toHaveCount(0);
    await expect(page.locator(".iss-table")).not.toHaveAttribute("aria-busy", "true");
    await expect(status.filter({ hasText: /^Updated / })).toBeVisible();
    await expect(status.filter({ hasText: /^Loading$/ })).toHaveCount(0);
  });

  test("an issue with no thread says so in its Linked threads card and offers one way to start and one to link", async ({ page }) => {
    await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
    await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
    // No thread links this issue: the real GET /api/issues/links answers {}.
    expect(await service.api("GET", "/api/issues/links")).toEqual({});
    const detail = page.getByRole("region", { name: "Issue details", exact: true });
    const card = detail.getByRole("group", { name: "Linked threads" });
    await expect(card).toContainText("No thread is linked to this issue yet.");
    await expect(detail.getByRole("button", { name: /^Start a thread/ })).toHaveCount(1);
    await expect(card.getByRole("button", { name: "Link to a thread…" })).toBeVisible();
    await expect(card.locator(".iss-threads > li")).toHaveCount(0);
    // Count actions in the detail because other issues have their own actions in the list.
    await expect(detail.getByRole("button", { name: "Start a thread", exact: true })).toBeVisible();
    await expect(detail.getByRole("button", { name: "Linked threads", exact: true })).toHaveCount(0);
  });

  test("at phone width the list and detail fit the page in their one-column layout", async ({ page }) => {
    await page.setViewportSize(PHONE);
    await page.goto(`${service.page}#/issues`);
    await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(rows(page)).toHaveCount(2);
    // The phone header links back to threads and omits the Updated line.
    await expect(page.getByRole("link", { name: "Back to threads" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Refresh", exact: true })).toBeVisible();
    await expectNewIssueControl(page);
    await expect(page.getByRole("button", { name: /^Tracker:/ })).toHaveCount(0);
    await expect(page.getByRole("button", { name: /^Sort:/ })).toHaveCount(0);
    await expect(page.getByRole("status").filter({ hasText: /^Updated / })).toHaveCount(0);
    // At phone width the labels and assignees have their own rows below the state.
    await expect(page.locator(".iss-head")).toBeHidden();
    const first = rows(page).first();
    await expect(first.locator(".iss-labels")).toBeVisible();
    await expect(first.locator(".iss-people")).toBeVisible();
    await expect(first.locator(".iss-open")).toHaveText("Retry the queue");
    await expect(first.locator(".iss-sub")).toContainText("#7 · GitHub · opened by grace");
    await expect(first.locator(".iss-state")).toBeVisible();
    await expect(first.locator(".iss-age")).toBeVisible();
    expect(await first.evaluate((element) => getComputedStyle(element).gridTemplateAreas)).toBe('"title age" "state age" "labels labels" "people people"');
    const box = await first.boundingBox();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(PHONE.width);
    await noHorizontalOverflow(page, "html");
    await noHorizontalOverflow(page, ".main");
    // On a phone the tracker moves into the Filters sheet, which is modal and leads with its groups.
    await page.getByRole("button", { name: "Filters", exact: true }).click();
    const sheet = page.getByRole("dialog", { name: "Filters" });
    await expect(sheet).toBeVisible();
    await expect(sheet).toHaveAttribute("aria-modal", "true");
    await expect(sheet.getByRole("group", { name: "Tracker" })).toBeVisible();
    await expect(sheet.getByRole("group", { name: "Labels" })).toBeVisible();
    await sheet.getByRole("button", { name: "Close", exact: true }).click();
    await expect(sheet).toBeHidden();
    // One issue at phone width: the detail's own back link is dropped for the shell's Back to Issues, the two columns stack
    // and the page still has no horizontal overflow.
    await first.getByRole("button", { name: "Retry the queue" }).click();
    await expect(page).toHaveURL(/#\/issues\/github\/o%2Fr\/7/);
    await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible();
    await expect(page.getByRole("link", { name: "Back to Issues" })).toBeVisible();
    await expect(page.locator("a.iss-back")).toHaveCount(0);
    expect(await page.locator(".iss-detail").evaluate((element) => getComputedStyle(element).paddingLeft)).toBe("16px");
    const left = await page.locator(".iss-left").boundingBox();
    const right = await page.locator(".iss-right").boundingBox();
    expect(right!.x).toBeCloseTo(left!.x, 0);
    expect(right!.y).toBeGreaterThan(left!.y);
    await expect(page.getByRole("group", { name: "Facts" })).toBeVisible();
    await noHorizontalOverflow(page, "html");
    await noHorizontalOverflow(page, ".main");
  });
});

test.describe("with a stand-in holding no issues", () => {
  let service: Service;

  test.beforeAll(async () => {
    ({ service } = await startProject({ forge: true, issues: true }));
    // The stand-in's file is the one the service's PATH `gh` reads, so this is the gh the service runs.
    service.ghEdit(0, { issues: [] });
    await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  });
  test.afterAll(() => service.stop());

  test("an empty tracker draws the empty-list block, and a filter that matches nothing draws the no-match block", async ({ page }) => {
    await page.goto(`${service.page}#/issues`);
    await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
    // The tracker's own counts are zero, the rows are gone, and the block names the connected scope.
    await expect(page.getByRole("button", { name: "Open 0", exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Closed 0", exact: true })).toBeVisible();
    await expect(page.getByRole("heading", { name: "No open issues", exact: true })).toBeVisible();
    await expect(page.getByText("Open issues from o/r on GitHub show up here.")).toBeVisible();
    await expect(page.getByText("Issues are created in the tracker itself.")).toHaveCount(0);
    await expect(rows(page)).toHaveCount(0);
    await expectNewIssueControl(page);
    // A filter with no match is the separate block, in the filter's own words, with Clear search in the toolbar.
    await search(page).fill("zebra");
    await search(page).press("Enter");
    await expect(page.getByText("No issue matches")).toBeVisible();
    await expect(page.getByText("Nothing in open issues matches “zebra”.")).toBeVisible();
    await expect(page.getByRole("button", { name: "Clear search", exact: true })).toBeVisible();
    await expect(page.getByRole("heading", { name: "No open issues", exact: true })).toHaveCount(0);
    await page.getByRole("button", { name: "Clear search", exact: true }).click();
    await expect(page.getByRole("heading", { name: "No open issues", exact: true })).toBeVisible();
    await expect(rows(page)).toHaveCount(0);
  });
});

test.describe("when the stand-in cannot answer", () => {
  let service: Service;
  /** The fixture's whole state and its issues, so a failure is restored exactly rather than replaced with invented data. */
  let fixtureState: Record<string, unknown>;

  const statePath = () => resolve(service.binDir, "..", "gh-state.json");
  const heldIssues = () => readForgeState(statePath()).issues;

  /** Replaces the stand-in's file atomically, as its own `save` does, so a reader sees one complete revision. */
  const writeState = (text: string) => {
    const release = acquireForgeLock(statePath());
    try {
      const pending = `${statePath()}.${process.pid}.spec`;
      writeFileSync(pending, text);
      renameSync(pending, statePath());
    } finally {
      release();
    }
  };
  const restoreState = () => writeState(JSON.stringify(fixtureState));

  test.beforeAll(async () => {
    ({ service } = await startProject({ forge: true, issues: true }));
    fixtureState = readForgeState(statePath());
    expect(Array.isArray(fixtureState.issues)).toBe(true);
    expect((fixtureState.issues as { number: number }[]).map((issue) => issue.number)).toContain(7);
    await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  });
  test.afterAll(async () => {
    // A failed assertion can leave the stand-in broken; restore the fixture it started with, then stop the service.
    if (fixtureState) restoreState();
    await service.stop();
  });

  test("a failing gh list is a 200 with the tracker in failed, so the list draws the failed block, not the error block", async ({ page }) => {
    // The stand-in throws while listing (state.issues is not an array), so the real `gh issue list` exits non-zero. The edit
    // is synchronous, and the read-back proves this service's `gh` is the file being changed before the page asks.
    service.ghEdit(0, { issues: "the stand-in cannot answer" });
    expect(heldIssues()).toBe("the stand-in cannot answer");
    try {
      const listed = page.waitForResponse(
        (response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues",
      );
      await page.goto(`${service.page}#/issues`);
      const answer = await listed;
      // The core folds a non-invalid tracker failure into `failed`: the route still answers 200 with no issues. The list's
      // `issue()` line is not in this print, so the service reads the failure as tracker_unavailable, not a missing issue.
      expect(answer.status()).toBe(200);
      expect(await answer.json()).toEqual({
        issues: [],
        counts: null,
        failed: [{ tracker: "github", message: "GitHub did not answer." }],
        next_cursors: {},
      });
      // The only selected tracker failed and no issue came back: the page draws the failed block, not the empty one.
      await expect(page.getByRole("heading", { name: "GitHub can’t be reached", exact: true })).toBeVisible();
      await expect(page.getByText("GitHub did not answer.", { exact: true })).toBeVisible();
      await expect(page.getByRole("button", { name: "Copy details", exact: true })).toBeVisible();
      await expect(rows(page)).toHaveCount(0);
      await expect(page.getByRole("button", { name: "Retry", exact: true })).toBeVisible();
      await expect(page.getByRole("heading", { name: "No open issues", exact: true })).toHaveCount(0);
      await expect(page.getByText("Open issues from o/r on GitHub show up here.")).toHaveCount(0);
    } finally {
      restoreState();
    }
  });

  test("the detail's failed read says what failed, and Retry loads it once the stand-in answers again", async ({ page }) => {
    // The stand-in cannot read its own state, so `gh issue view` exits non-zero before it can print an issue. The file is
    // invalid JSON rather than the string above: Node prints the failing source line, and the string case happens to print
    // `Could not resolve to an Issue…` from the stand-in's own line, which the service (rightly) reads as not_found.
    writeState("{ the stand-in cannot read its state");
    expect(() => readForgeState(statePath())).toThrow(SyntaxError);
    try {
      const item = page.waitForResponse(
        (response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/item",
      );
      await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
      const itemResponse = await item;
      // GET /api/issues/item rejects (502), unlike the list: the page draws the error block with its one repair.
      expect(itemResponse.status()).toBe(502);
      expect(await itemResponse.json()).toEqual({ code: "tracker_unavailable", message: "GitHub did not answer." });
      const detail = page.getByRole("region", { name: "Issue details", exact: true });
      const failed = detail.getByRole("alert").filter({ hasText: "Couldn’t load this issue" });
      const body = detail.locator(".iss-body");
      const facts = detail.getByRole("group", { name: "Facts" });
      const comment = detail.getByRole("form", { name: "Comment" });
      await expect(failed).toBeVisible({ timeout: 30_000 });
      await expect(failed).toContainText("Nothing changed.");
      await expect(failed.getByRole("button", { name: "Retry", exact: true })).toBeVisible();
      // The layout stays mounted to preserve drafts. A failed first read has no issue or actions.
      await expect(body).toHaveCount(0);
      await expect(facts).toHaveCount(0);
      await expect(comment).toHaveCount(0);
      await expect(detail.getByRole("button", { name: "Start a thread", exact: true })).toHaveCount(0);
      // The stand-in answers again, and Retry is the page's own real read: the issue appears without a reload.
      restoreState();
      const retried = page.waitForResponse(
        (response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/item",
      );
      await failed.getByRole("button", { name: "Retry", exact: true }).click();
      expect((await retried).status()).toBe(200);
      await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible();
      await expect(body.first()).toContainText("The queue stalls when the worker restarts.");
      await expect(facts).toContainText("grace");
      await expect(comment.getByRole("textbox", { name: "Comment" })).toBeVisible();
      await expect(detail.getByRole("button", { name: "Start a thread", exact: true })).toBeVisible();
      await expect(failed).toHaveCount(0);
    } finally {
      restoreState();
    }
  });
});
