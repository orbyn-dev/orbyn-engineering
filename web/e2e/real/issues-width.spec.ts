import { expect, test, type Page } from "@playwright/test";
import { resolve } from "node:path";
import { readForgeState } from "./forge-state";
import { startProject, type Service } from "./service";

/**
 * F68: the Issues page at 700 px (the 600 to 899 band, `layoutForWidth` "small") and a GitHub title-only update, against a
 * real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh` (no real GitHub: the connection names the `o/r` scope).
 *
 * At 700 px two things decide the layout, and they disagree on purpose. `useLayoutWidth()` says "small" (not "phone"), so the
 * JS-chosen pieces are the wide ones: the tracker and Sort controls and the `/` hint are drawn, Filters is a popover (not the
 * modal sheet, and without the Tracker group), the page bar keeps its Updated line, and the detail keeps its own back link.
 * The CSS `@media (max-width: 760px)` rule in `issues.css` is a viewport query, so it already applies: the rows use the
 * stacked grid, with labels and assignees below the title and state. The detail columns stack with 16 px padding.
 * Neither view may scroll sideways.
 *
 * The update case posts `{ tracker, scope, key, title }` straight to the service. The stand-in logs each call's arguments
 * only, not its stdin, so the PATCH body is not recorded: "only `title`" is shown by the one PATCH call and by the stored
 * issue's body, labels and assignees staying as they were (the stand-in writes only the fields a PATCH carries). A PATCH that
 * also re-sent a field with its old value could not be told apart here; `github_write_tests.rs` pins the exact body.
 */

test.setTimeout(45_000);

const SMALL = { width: 700, height: 900 };

const rows = (page: Page) => page.locator(".iss-rows > li");

/** The element has no horizontal overflow: the real answer fits the 700 px viewport. */
async function noHorizontalOverflow(page: Page, selector: string) {
  const widths = await page.locator(selector).evaluate((element) => ({
    scroll: element.scrollWidth,
    client: element.clientWidth,
  }));
  expect(widths.scroll).toBeLessThanOrEqual(widths.client);
}

test.describe("at 700 px", () => {
  let service: Service;

  test.beforeAll(async () => {
    ({ service } = await startProject({ forge: true, issues: true }));
    await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  });
  test.afterAll(() => service.stop());
  test.beforeEach(async ({ page }) => {
    await page.setViewportSize(SMALL);
  });

  test("the list stacks row metadata with the wide toolbar, and Filters is a popover", async ({ page }) => {
    await page.goto(`${service.page}#/issues`);
    await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(rows(page)).toHaveCount(2);
    expect(await page.evaluate(() => window.innerWidth)).toBe(SMALL.width);
    // The layout is "small", not "phone": the page bar keeps its Updated line, and the toolbar keeps the tracker, Sort and `/`.
    await expect(page.getByRole("status").filter({ hasText: /^Updated / })).toBeVisible();
    await expect(page.getByRole("button", { name: "Refresh", exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: /^Tracker:/ })).toBeVisible();
    await expect(page.getByRole("button", { name: /^Sort:/ })).toBeVisible();
    await expect(page.locator(".iss-search kbd")).toBeVisible();
    await expect(page.getByRole("button", { name: "Filters", exact: true })).toBeVisible();
    // The 760 px rule applies at 700: the header disappears and metadata moves below the title and state.
    await expect(page.locator(".iss-head")).toBeHidden();
    const first = rows(page).first();
    await expect(first.locator(".iss-open")).toHaveText("Retry the queue");
    await expect(first.locator(".iss-sub")).toContainText("#7 · GitHub · opened by grace");
    const label = first.locator(".iss-labels .iss-label");
    const assignee = first.locator(".iss-people .iss-avatar");
    await expect(label).toBeVisible();
    await expect(label).toHaveText("bug");
    await expect(assignee).toBeVisible();
    await expect(assignee).toHaveAttribute("title", "me");
    await expect(first.locator(".iss-state")).toBeVisible();
    await expect(first.locator(".iss-age")).toBeVisible();
    expect(await first.evaluate((element) => getComputedStyle(element).gridTemplateAreas)).toBe('"title age" "state age" "labels labels" "people people"');
    const labelBox = await label.boundingBox();
    const avatarBox = await assignee.boundingBox();
    expect(avatarBox!.y).toBeGreaterThanOrEqual(labelBox!.y + labelBox!.height);
    const box = await first.boundingBox();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(SMALL.width);
    await noHorizontalOverflow(page, "html");
    await noHorizontalOverflow(page, ".main");
    // Filters is the popover of the wide layout: a dialog that is not modal, with Labels and Assignee. State stays in the toolbar.
    const states = page.locator(".iss-toolbar").getByRole("group", { name: "State" });
    await expect(states.getByRole("button", { name: "Open · 2" })).toHaveAttribute("aria-pressed", "true");
    await page.getByRole("button", { name: "Filters", exact: true }).click();
    const panel = page.getByRole("dialog", { name: "Filters" });
    await expect(panel).toBeVisible();
    await expect(panel).not.toHaveAttribute("aria-modal", "true");
    await expect(panel.getByRole("group", { name: "State" })).toHaveCount(0);
    await expect(panel.getByRole("group", { name: "Assignee" })).toBeVisible();
    await expect(panel.getByRole("group", { name: "Labels" })).toBeVisible();
    await expect(panel.getByRole("group", { name: "Tracker" })).toHaveCount(0);
    await noHorizontalOverflow(page, "html");
    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
  });

  test("one issue stacks its columns, keeps its own back link and does not scroll sideways", async ({ page }) => {
    await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
    await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(page.locator(".iss-body").first()).toContainText("The queue stalls when the worker restarts.");
    // Not the phone layout, so the detail draws its own back link (`phone ? null : back`).
    await expect(page.locator("a.iss-back")).toBeVisible();
    // The 760 px rule: 16 px side padding and one column, the right column under the left one at the same x.
    expect(await page.locator(".iss-detail").evaluate((element) => getComputedStyle(element).paddingLeft)).toBe("16px");
    const left = await page.locator(".iss-left").boundingBox();
    const right = await page.locator(".iss-right").boundingBox();
    expect(right!.x).toBeCloseTo(left!.x, 0);
    expect(right!.y).toBeGreaterThan(left!.y);
    expect(right!.x + right!.width).toBeLessThanOrEqual(SMALL.width);
    await expect(page.getByRole("group", { name: "Facts" })).toBeVisible();
    await noHorizontalOverflow(page, "html");
    await noHorizontalOverflow(page, ".main");
  });
});

test.describe("a GitHub title-only update", () => {
  let service: Service;

  const statePath = () => resolve(service.binDir, "..", "gh-state.json");
  const stored = (number: number) => (readForgeState(statePath()).issues as { number: number; title: string; body: string; labels: { name: string }[]; assignees: { login: string }[] }[]).find((issue) => issue.number === number);
  const patches = () => service.ghCalls().filter((call) => call.join(" ") === "api -X PATCH repos/o/r/issues/7 --input -").length;

  test.beforeAll(async () => {
    ({ service } = await startProject({ forge: true, issues: true }));
    await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  });
  test.afterAll(() => service.stop());

  test("writes one PATCH with the new title and leaves the body, labels and assignees as they were", async () => {
    type Detail = { tracker: string; scope: string; key: string; title: string; body: string; labels: { name: string }[]; assignees: { login: string }[] };
    const before = await service.api<Detail>("GET", "/api/issues/item?tracker=github&scope=o%2Fr&key=7");
    expect(before.title).toBe("Retry the queue");
    const held = stored(7)!;
    const calls = patches();
    const title = "Retry the queue after a restart";
    const answer = await service.api<Detail>("POST", "/api/issues/item/update", { tracker: "github", scope: "o/r", key: "7", title });
    // The service answers the issue as the tracker now stores it: the new title, everything else as read before.
    expect(answer).toMatchObject({ tracker: "github", scope: "o/r", key: "7", title, body: before.body });
    expect(answer.labels.map((label) => label.name)).toEqual(before.labels.map((label) => label.name));
    expect(answer.assignees.map((who) => who.login)).toEqual(before.assignees.map((who) => who.login));
    expect(answer.labels.map((label) => label.name)).toEqual(["bug"]);
    // Exactly one PATCH reached the stand-in; the log holds its arguments, not its body.
    expect(patches()).toBe(calls + 1);
    // The stand-in's own stored issue: the title moved, and the body, labels and assignees are the ones it held before.
    const after = stored(7)!;
    expect(after.title).toBe(title);
    expect(after.body).toBe(held.body);
    expect(after.labels).toEqual(held.labels);
    expect(after.assignees).toEqual(held.assignees);
    // A fresh detail read agrees, and #12 was not touched.
    expect((await service.api<Detail>("GET", "/api/issues/item?tracker=github&scope=o%2Fr&key=7")).title).toBe(title);
    expect(stored(12)!.title).toBe("Tidy the docs");
  });
});
