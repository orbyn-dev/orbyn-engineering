import { expect, test, type Locator, type Page } from "@playwright/test";
import { frameEvidence } from "./frame-evidence";
import { startProject, type PullFixture, type Service } from "./service";

/**
 * Narrow-window and phone layouts of the two forge-backed frames against a real `orbynd` and the stand-in `gh`:
 *
 * - palette-prs-narrow: at 640×700, `.palette` takes `min(576px, calc(100vw - 32px))` (576 px), a long pull request title
 *   cuts with an ellipsis while `#number` stays whole on one line at the end of the row, and nothing overflows sideways.
 * - t3gap-linked-pr-phone: at 390×844, `#/pulls/:project/:number` switches `.pull-cols` to one track (`minmax(0, 1fr)` under
 *   `@media (max-width: 899px)`), stacking Change breakdown and Linked threads in a single column below the tabs with no
 *   horizontal overflow.
 */

test.setTimeout(90_000);

const NARROW = { width: 640, height: 700 };
const PHONE = { width: 390, height: 844 };
const PAGE_READY = 30_000;

const LONG_PR_TITLE =
  "Show the project icon in the pull request list and keep long branch names aligned across every narrow window";
const LONG_THREAD_TITLE =
  "Investigate why the login redirect drops the next destination when returning from an external sign-in provider";

const fixtures: PullFixture[] = [
  {
    number: 142,
    title: LONG_PR_TITLE,
    createdAt: "2026-08-01T00:00:00Z",
    headRefName: "fix/login",
    baseRefName: "main",
    author: { login: "ada" },
    files: [
      { filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: "@@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more" },
      { filename: "src/b.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+b" },
    ],
  },
];

let service: Service;
let projectId = "";
let threadId = "";

const rect = (locator: Locator) =>
  locator.evaluate((element) => {
    const box = element.getBoundingClientRect();
    return { x: box.x, y: box.y, right: box.right, bottom: box.bottom, width: box.width, height: box.height };
  });

async function noHorizontalOverflow(page: Page, selector: string) {
  const widths = await page.locator(selector).first().evaluate((element) => ({ scroll: element.scrollWidth, client: element.clientWidth }));
  expect(widths.scroll, `${selector} scrolls sideways`).toBeLessThanOrEqual(widths.client);
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: fixtures }));
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: LONG_THREAD_TITLE,
  });
  threadId = thread.id;
  await service.api("POST", `/api/threads/${threadId}/pulls`, { number: 142 });
});

test.afterAll(async () => {
  await service?.stop();
});

test("palette-prs-narrow: command palette width, truncated PR title, whole #number at row end, and no horizontal overflow at 640 px", async ({
  page,
}) => {
  await page.setViewportSize(NARROW);
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible({ timeout: PAGE_READY });
  expect(await page.evaluate(() => window.innerWidth)).toBe(NARROW.width);

  await page.keyboard.press("ControlOrMeta+k");
  const dialog = page.getByRole("dialog", { name: "Search chats" });
  await expect(dialog).toBeVisible();

  // `.palette` sets `width: min(576px, calc(100vw - 32px))` -> 576 px inside a 640 px viewport.
  const dialogBox = await rect(dialog);
  expect(dialogBox.width).toBeCloseTo(576, 0);
  expect(dialogBox.x).toBeGreaterThanOrEqual(15);
  expect(dialogBox.right).toBeLessThanOrEqual(NARROW.width - 15);

  await dialog.getByRole("combobox", { name: "Search" }).fill("project icon");
  await expect(dialog.getByText("Pull requests", { exact: true })).toBeVisible({ timeout: 20_000 });
  const pullRow = dialog.getByRole("button", { name: /Show the project icon/ });
  await expect(pullRow).toBeVisible({ timeout: 20_000 });
  await expect(pullRow).toContainText("#142");

  // Long PR title truncates with ellipsis (`overflow: hidden; text-overflow: ellipsis; white-space: nowrap`).
  const title = pullRow.locator(".palette-title");
  await expect(title).toHaveText(LONG_PR_TITLE);
  const titleMetrics = await title.evaluate((el) => {
    const style = getComputedStyle(el);
    return {
      overflowX: style.overflowX,
      textOverflow: style.textOverflow,
      whiteSpace: style.whiteSpace,
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
    };
  });
  expect(titleMetrics.overflowX).toBe("hidden");
  expect(titleMetrics.textOverflow).toBe("ellipsis");
  expect(titleMetrics.whiteSpace).toBe("nowrap");
  expect(titleMetrics.scrollWidth).toBeGreaterThan(titleMetrics.clientWidth);

  // `#142` stays whole on one line at the right end of the row.
  const meta = pullRow.locator("span").last();
  await expect(meta).toHaveText("#142");
  const [rowBox, titleBox, metaBox] = await Promise.all([rect(pullRow), rect(title), rect(meta)]);
  expect(metaBox.x).toBeGreaterThanOrEqual(titleBox.right - 1);
  expect(metaBox.right).toBeLessThanOrEqual(rowBox.right + 1);
  expect(rowBox.right - metaBox.right).toBeLessThan(20);
  const metaMetrics = await meta.evaluate((el) => {
    const style = getComputedStyle(el);
    const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.5;
    const range = document.createRange();
    range.selectNodeContents(el);
    return {
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
      lineCount: range.getClientRects().length,
      height: el.getBoundingClientRect().height,
      lineHeight,
    };
  });
  expect(metaMetrics.scrollWidth).toBeLessThanOrEqual(metaMetrics.clientWidth);
  expect(metaMetrics.lineCount).toBe(1);
  expect(metaMetrics.height).toBeLessThanOrEqual(metaMetrics.lineHeight + 2);

  await noHorizontalOverflow(page, "html");
  await noHorizontalOverflow(page, ".palette");
  await noHorizontalOverflow(page, ".palette-list");
  expect(await pullRow.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await frameEvidence(page, "palette-prs-narrow");
});

test("t3gap-linked-pr-phone: Change breakdown and Linked threads stack in a single column below tabs with no horizontal overflow at 390×844", async ({
  page,
}) => {
  await page.setViewportSize(PHONE);
  await page.goto(`${service.page}#/pulls/${encodeURIComponent(projectId)}/142`);
  expect(await page.evaluate(() => window.innerWidth)).toBe(PHONE.width);

  const article = page.getByRole("article", { name: LONG_PR_TITLE });
  await expect(article).toBeVisible({ timeout: PAGE_READY });

  const tabs = article.getByRole("tablist", { name: "Pull request" });
  await expect(tabs).toBeVisible();

  const cols = article.locator(".pull-cols");
  const tracks = await cols.evaluate((el) => getComputedStyle(el).gridTemplateColumns.trim().split(/\s+/));
  expect(tracks).toHaveLength(1);
  expect(await article.locator(".pull-page-body").evaluate((el) => getComputedStyle(el).paddingLeft)).toBe("16px");

  const breakdown = article.locator(".pull-breakdown");
  await expect(breakdown).toContainText("Change breakdown", { timeout: PAGE_READY });
  await expect(breakdown).toContainText("2 files");
  const totals = article.locator(".pull-page-tabbar .pull-tab-diff");
  const added = totals.locator(".pull-tab-add");
  const deleted = totals.locator(".pull-tab-del");
  await expect(added).toHaveText("+3");
  await expect(deleted).toHaveText("−1");
  await expect(added).toBeInViewport({ ratio: 1 });
  await expect(deleted).toBeInViewport({ ratio: 1 });
  await expect(breakdown.locator(".pull-num")).toHaveCount(0);

  const linked = article.locator(".pull-linked");
  await expect(linked).toContainText("Linked threads · 1", { timeout: PAGE_READY });
  const linkedRow = linked.locator(".pull-linked-row").first();
  await expect(linkedRow).toContainText(LONG_THREAD_TITLE);

  const [colsBox, mainBox, sideBox, tabsBox, breakdownBox, linkedBox, linkedRowBox] = await Promise.all([
    rect(cols),
    rect(article.locator(".pull-main")),
    rect(article.locator(".pull-side")),
    rect(tabs),
    rect(breakdown),
    rect(linked),
    rect(linkedRow),
  ]);

  // Single-column `.pull-cols`: `.pull-main` and `.pull-side` share the column x/width and `.pull-side` stacks below `.pull-main`.
  expect(mainBox.x).toBeCloseTo(colsBox.x, 0);
  expect(sideBox.x).toBeCloseTo(mainBox.x, 0);
  expect(mainBox.width).toBeCloseTo(colsBox.width, 0);
  expect(sideBox.width).toBeCloseTo(colsBox.width, 0);
  expect(sideBox.y).toBeGreaterThanOrEqual(mainBox.bottom - 1);

  // Change breakdown and Linked threads sit below the tabs, stacked vertically in one column inside the 390 px screen.
  expect(breakdownBox.y).toBeGreaterThanOrEqual(tabsBox.bottom - 1);
  expect(linkedBox.y).toBeGreaterThanOrEqual(tabsBox.bottom - 1);
  expect(linkedBox.y).toBeGreaterThanOrEqual(breakdownBox.bottom - 1);
  expect(linkedBox.x).toBeCloseTo(breakdownBox.x, 0);
  expect(linkedBox.width).toBeCloseTo(breakdownBox.width, 0);
  for (const card of [breakdownBox, linkedBox]) {
    expect(card.x).toBeGreaterThanOrEqual(0);
    expect(card.right).toBeLessThanOrEqual(PHONE.width + 1);
    expect(card.width).toBeGreaterThan(PHONE.width / 2);
  }
  expect(linkedRowBox.right).toBeLessThanOrEqual(linkedBox.right + 1);

  await noHorizontalOverflow(page, "html");
  await noHorizontalOverflow(page, ".pull-page-body");
  await noHorizontalOverflow(page, ".pull-cols");
  await noHorizontalOverflow(page, ".pull-breakdown");
  await noHorizontalOverflow(page, ".pull-linked");
  await frameEvidence(page, "t3gap-linked-pr-phone");
});
