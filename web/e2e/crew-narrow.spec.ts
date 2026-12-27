import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * #1006: the 640 px sweep's three shared narrow rules were only ever seen by eye on Settings and the
 * thread header, because Crew could not be opened in the dev mock. These cases open the real
 * Settings › Crew pages at a 640 px window, where the Settings list leaves the page about 324 px,
 * and at 1280 px, then measure the boxes the rules draw:
 *
 * - the tile grids (`.cx-t15map`, and `.cx-t10g` with its own narrow layout) keep the 150 px floor
 *   and one column on a narrow page, and their drawn columns again on a wide one;
 * - a header row (`.cx-t10hd`) takes its own row instead of overflowing a narrow page, and one row
 *   again when there is width for it.
 *
 * Every page here uses the mock scenarios the Crew E2E cases already run, so it holds the same
 * sample reads as its Preview frame.
 */

const NARROW = 640;
const WIDE = 1280;
/** One 12.5 px header row with its 8 px box: anything taller has wrapped onto a second row. */
const ONE_ROW = 40;

/**
 * What each page draws at a wide window: the tile columns the drawing gives it, and whether its
 * header row wraps at narrow width.
 */
const PAGES = [
  { name: "the review coverage page", route: "#/settings/crew/capacity/coverage?repo=p-app", scenario: "crew-capacity", wideColumns: 3, wraps: true },
  { name: "the escape log", route: "#/settings/crew/escapes?repo=p-app", scenario: "crew-escapes", wideColumns: 4, wraps: false },
] as const;

async function openCrew(page: Page, route: string, scenario: string) {
  // Enter the intended deep link on first boot, before the root route can restore another page.
  const to = encodeURIComponent(`/${route}`);
  await page.goto(`/__mock/scenario/${scenario}?to=${to}`, { waitUntil: "domcontentloaded" });
}

/** The page's own frame, and the boxes the three rules decide, as the browser painted them. */
async function boxes(page: Page) {
  return page.evaluate(() => {
    const rect = (node: Element) => {
      const box = node.getBoundingClientRect();
      return { top: box.top, bottom: box.bottom, left: box.left, right: box.right, width: box.width, height: box.height };
    };
    const grids = (selector: string) =>
      [...document.querySelectorAll(selector)].map((node) => ({
        box: rect(node),
        children: [...node.children].map((child) => rect(child)),
      }));
    const frame = document.querySelector(".cx-frame");
    if (!(frame instanceof HTMLElement)) throw new Error("no .cx-frame");
    const doc = document.documentElement;
    return {
      sideways: doc.scrollWidth - doc.clientWidth,
      tiles: [...grids(".cx-t15map"), ...grids(".cx-t10g")],
      headers: grids(".cx-t10hd"),
    };
  });
}

/** The document itself never scrolls sideways: a narrow rule that failed would widen it. */
function expectNoSidewaysScroll(measured: { sideways: number }) {
  expect(measured.sideways, "the page scrolls sideways").toBeLessThanOrEqual(1);
}

/**
 * Every tile keeps the 150 px floor inside its grid, and the row holds the columns it draws:
 * one on a narrow page, and `columns` on a wide one.
 */
function expectTiles(tiles: { box: { right: number; width: number }; children: { left: number; right: number; width: number }[] }[], columns: number) {
  expect(tiles.length, "tile grids on the page").toBeGreaterThan(0);
  for (const tile of tiles) {
    expect(tile.children.length, "tiles in a grid").toBeGreaterThan(1);
    for (const child of tile.children) {
      expect(child.width, "a tile narrower than 150 px").toBeGreaterThanOrEqual(150);
      expect(child.right, "a tile past its grid").toBeLessThanOrEqual(tile.box.right + 1);
    }
    const lefts = new Set(tile.children.map((child) => Math.round(child.left))).size;
    expect(lefts, "tile columns").toBe(Math.min(columns, tile.children.length));
  }
}

/** A wrapped row stays inside its row: an item that could not wrap would reach past the page. */
function expectHeaders(headers: { box: { right: number; width: number }; children: { right: number }[] }[]) {
  expect(headers.length, "header rows on the page").toBeGreaterThan(0);
  for (const header of headers) {
    for (const child of header.children) {
      expect(child.right, "a header item past its row").toBeLessThanOrEqual(header.box.right + 1);
    }
  }
}

for (const { name, route, scenario, wideColumns, wraps } of PAGES) {
  test(`${name} keeps one tile column and a wrapped header at ${NARROW}px`, async ({ page }) => {
    await page.setViewportSize({ width: NARROW, height: 900 });
    await openCrew(page, route, scenario);
    await expect(page.locator(".cx-t15map, .cx-t10g").first()).toBeVisible();

    const measured = await boxes(page);
    expectNoSidewaysScroll(measured);
    expectTiles(measured.tiles, 1);
    expectHeaders(measured.headers);
    for (const header of measured.headers) {
      if (wraps) expect(header.box.height, "the header stays on one row").toBeGreaterThan(ONE_ROW);
      else expect(header.box.height, "the header wrapped with room to spare").toBeLessThanOrEqual(ONE_ROW);
    }
  });

  test(`${name} keeps its drawn columns and header row at ${WIDE}px`, async ({ page }) => {
    await page.setViewportSize({ width: WIDE, height: 900 });
    await openCrew(page, route, scenario);
    await expect(page.locator(".cx-t15map, .cx-t10g").first()).toBeVisible();

    const measured = await boxes(page);
    expectNoSidewaysScroll(measured);
    expectTiles(measured.tiles, wideColumns);
    expectHeaders(measured.headers);
    for (const header of measured.headers) {
      expect(header.box.height, "the header wrapped with room to spare").toBeLessThanOrEqual(ONE_ROW);
    }
  });
}

/**
 * Legacy `#/crew/review/dashboard` opens the dashboard subview. Return to Activity to see its filters;
 * verify the filter, Reviewer ledger, and zero horizontal overflow across narrow and wide viewports.
 */
test(`legacy #/crew/review/dashboard opens the dashboard and reaches Reviewer without sideways scroll at ${NARROW}px, 480px, and ${WIDE}px`, async ({ page }) => {
  await page.setViewportSize({ width: NARROW, height: 900 });
  await openCrew(page, "#/crew/review/dashboard?repo=p-app", "crew");
  await expect(page).toHaveURL(/#\/crew\/activity\?filter=reviewer&view=dashboard&project=p-app$/);
  const dashboard = page.getByRole("region", { name: "Crew dashboard" });
  for (const width of [NARROW, 480, WIDE]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(dashboard).toBeVisible();
    const sideways = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    expect(sideways, `dashboard overflow at ${width}px`).toBeLessThanOrEqual(0);
  }
  await page.getByRole("button", { name: /Back to Activity/ }).click();
  await expect(page).toHaveURL(/#\/crew\/activity\?project=p-app$/);
  await page.getByRole("button", { name: "Reviewer", exact: true }).click();
  await expect(page.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Reviewer", exact: true })).toHaveAttribute("aria-pressed", "true");

  for (const width of [NARROW, 480, WIDE]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(page.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
    const sideways = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    expect(sideways, `horizontal overflow at ${width}px`).toBeLessThanOrEqual(0);
  }
});

/** #1667: the escape detail's two columns, and each Timeline row's time against its text, as the browser painted them. */
async function escapeDetailBoxes(page: Page) {
  return page.evaluate(() => {
    const box = (node: Element | null) => {
      if (!node) throw new Error("missing node");
      const rect = node.getBoundingClientRect();
      return { top: rect.top, bottom: rect.bottom, left: rect.left, right: rect.right, width: rect.width };
    };
    const doc = document.documentElement;
    const row = document.querySelector(".cx-t14tl > div:not(.cx-h)");
    return {
      sideways: doc.scrollWidth - doc.clientWidth,
      timeline: box(document.querySelector(".cx-t14tl")),
      column: box(document.querySelector(".cx-t14col")),
      time: box(row?.querySelector(".cx-t") ?? null),
      text: box(row?.lastElementChild ?? null),
      page: box(document.querySelector(".cx-t14pg")),
    };
  });
}

test(`the escape detail stacks into one column, boxes first, at ${NARROW}px and sits in two at ${WIDE}px`, async ({ page }) => {
  await page.setViewportSize({ width: NARROW, height: 900 });
  await openCrew(page, "#/settings/crew/escapes/detail?id=esc-returnto&repo=p-app", "crew-escapes");
  await expect(page.locator(".cx-t14two")).toBeVisible();
  const narrow = await escapeDetailBoxes(page);
  expectNoSidewaysScroll(narrow);
  expect(Math.round(narrow.timeline.left), "one column").toBe(Math.round(narrow.column.left));
  expect(narrow.timeline.top, "the boxes come before the Timeline").toBeGreaterThanOrEqual(narrow.column.bottom - 1);
  expect(narrow.timeline.right, "the Timeline stays in the page").toBeLessThanOrEqual(narrow.page.right + 1);
  expect(narrow.time.bottom, "the time sits on a line above the text").toBeLessThanOrEqual(narrow.text.top + 1);
  expect(narrow.text.width, "the text is not squeezed to a character").toBeGreaterThan(150);

  await page.setViewportSize({ width: WIDE, height: 900 });
  await expect(page.locator(".cx-t14two")).toBeVisible();
  const wide = await escapeDetailBoxes(page);
  expect(wide.column.left, "the boxes sit beside the Timeline").toBeGreaterThan(wide.timeline.right - 1);
  expect(wide.time.left, "the time sits in front of the text").toBeLessThan(wide.text.left);
});

/** Legacy `#/crew/review` redirects to 3-tab Crew Home Activity (Reviewer filter) inside 640 and 320 px windows. */
for (const width of [640, 320]) {
  test(`the redirected Activity Reviewer view stays inside a ${width} px window`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await openCrew(page, "#/crew/review", "crew");
    await expect(page).toHaveURL(/#\/crew\/activity\?filter=reviewer$/);
    await expect(page.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Reviewer", exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("list", { name: "Crew activity" })).toBeVisible();
    const overflow = await page.evaluate(() => ({
      page: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      rows: [...document.querySelectorAll(".ch-pv-row")].map((row) => row.getBoundingClientRect().right - window.innerWidth),
    }));
    expect(overflow.page).toBeLessThanOrEqual(0);
    for (const right of overflow.rows) expect(right).toBeLessThanOrEqual(0);
  });
}


// #1006/#1667: the approved narrow rule also applies below the original 640px check.
for (const width of [390, 460]) {
  for (const id of ["esc-returnto", "esc-cookie"]) {
    test(`the escape detail ${id} keeps its content at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await openCrew(page, `#/settings/crew/escapes/detail?id=${id}&repo=p-app`, "crew-escapes");
      await expect(page.locator(".cx-t14two")).toBeVisible();
      const narrow = await escapeDetailBoxes(page);
      expectNoSidewaysScroll(narrow);
      expect(Math.round(narrow.timeline.left), "one column").toBe(Math.round(narrow.column.left));
      expect(narrow.timeline.top, "boxes precede Timeline").toBeGreaterThanOrEqual(narrow.column.bottom - 1);
      expect(narrow.timeline.right, "Timeline stays in page").toBeLessThanOrEqual(narrow.page.right + 1);
      expect(narrow.time.bottom, "time above text").toBeLessThanOrEqual(narrow.text.top + 1);
      expect(narrow.text.width, "readable Timeline text").toBeGreaterThan(150);

      const headings = page.locator(".cx-t14col h6").filter({ hasText: /^(The check|Counted against)/ });
      await expect(headings).toHaveCount(2);
      const clipping = await headings.evaluateAll((nodes) => nodes.map((node) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        const text = range.getBoundingClientRect();
        let left = 0;
        let right = window.innerWidth;
        let parent: Element | null = node;
        while (parent) {
          const style = getComputedStyle(parent);
          if (["hidden", "clip", "auto", "scroll"].includes(style.overflowX)) {
            const bounds = parent.getBoundingClientRect();
            left = Math.max(left, bounds.left);
            right = Math.min(right, bounds.right);
          }
          parent = parent.parentElement;
        }
        return { label: node.textContent, left: text.left, right: text.right, width: text.width, clipLeft: left, clipRight: right };
      }));
      for (const label of clipping) {
        expect(label.width, `${label.label} has visible text geometry`).toBeGreaterThan(0);
        expect(label.left, `${label.label} begins inside its clipping region`).toBeGreaterThanOrEqual(label.clipLeft - 1);
        expect(label.right, `${label.label} ends inside its clipping region`).toBeLessThanOrEqual(label.clipRight + 1);
      }
    });
  }
}

/**
 * How the facts box (`.cx-fkv`) draws each key and its value, as the browser painted them. The page's fixed 96 px key column
 * wraps a label over three lines once Settings' list leaves the page about 320 px, so below 460 px the box is one column and
 * every key sits above its value; above it the two sit on one row again.
 */
async function factsShape(page: Page) {
  return page.evaluate(() => {
    const box = document.querySelector(".cx-t14pg .cx-fbx .cx-fkv");
    if (!(box instanceof HTMLElement)) throw new Error("no facts box");
    const cells = [...box.children].map((node) => node.getBoundingClientRect());
    if (cells.length < 4) throw new Error(`the facts box drew ${cells.length} cells`);
    const shapes = new Set<string>();
    for (let at = 0; at + 1 < cells.length; at += 2) {
      const key = cells[at]!;
      const value = cells[at + 1]!;
      const stacked = key.bottom <= value.top + 1;
      const beside = Math.abs(key.top - value.top) < 2 && key.right <= value.left + 1;
      shapes.add(stacked ? "stacked" : beside ? "beside" : "neither");
    }
    return [...shapes].join(",");
  });
}

test(`the review coverage facts box stacks its keys above their values at ${NARROW}px, and not at ${WIDE}px`, async ({ page }) => {
  await page.setViewportSize({ width: NARROW, height: 900 });
  await openCrew(page, "#/settings/crew/capacity/coverage?repo=p-app", "crew-capacity");
  await expect(page.locator(".cx-t14pg .cx-fbx .cx-fkv").first()).toBeVisible();
  await expect.poll(() => factsShape(page), { message: "every key above its value at the narrow width" }).toBe("stacked");

  // The same page in a window with room for the design's key column: beside again, so the rule is a width rule, not a permanent one.
  await page.setViewportSize({ width: WIDE, height: 900 });
  await expect.poll(() => factsShape(page), { message: "every key beside its value at the wide width" }).toBe("beside");
});

test("keyboard navigation reaches Crew activity, Inbox and the team", async ({ page }) => {
  await openCrew(page, "#/crew/team", "crew");
  const nav = page.getByRole("navigation", { name: "Workspace" });
  await expect(nav.getByRole("link", { name: "Crew", exact: true })).toHaveAttribute("aria-current", "page");
  await expect(nav.getByRole("link", { name: "Team", exact: true })).toHaveCount(0);
  const activity = await nav.getByRole("link", { name: "Activity", exact: true }).boundingBox();
  const tools = await nav.getByRole("button", { name: "Tools & Apps", exact: true }).boundingBox();
  const gap = tools!.y - activity!.y - activity!.height;
  expect(gap).toBeGreaterThanOrEqual(8);
  expect(gap).toBeLessThanOrEqual(12);
  await nav.getByRole("link", { name: "Crew", exact: true }).focus();
  await page.keyboard.press("Tab");
  await expect(nav.getByRole("link", { name: "Activity", exact: true })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/crew\/activity\?project=p-app$/);
  const reviewer = page.getByRole("button", { name: "Reviewer", exact: true });
  await reviewer.press("Enter");
  await expect(reviewer).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
  await nav.getByRole("link", { name: /^Inbox/ }).press("Enter");
  await expect(page).toHaveURL(/#\/crew\/inbox$/);
  await expect(page.getByRole("list", { name: "Needs you" })).toBeVisible();
  await nav.getByRole("link", { name: "Crew", exact: true }).press("Enter");
  await expect(page).toHaveURL(/#\/crew\/team\?project=p-app$/);
  await expect(page.getByRole("list", { name: "Crew team" })).toBeVisible();
});

test("changes Settings -> Crew thread mode with the keyboard and the setting sticks", async ({ page }) => {
  await openCrew(page, "#/settings/crew", "crew");
  await expect(page.getByRole("heading", { name: "Default team template" })).toBeVisible();
  const modeTabs = page.getByRole("tablist", { name: "Default mode for new threads" });
  const team = modeTabs.getByRole("tab", { name: "Chief of Staff (Team)" });
  const solo = modeTabs.getByRole("tab", { name: "Solo" });
  await expect(team).toHaveAttribute("aria-selected", "true");
  // The settings fieldset is disabled until the profile finishes loading.
  await expect(team).toBeEnabled();
  await team.focus();
  await expect(team).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(solo).toHaveAttribute("aria-selected", "true");
  await page.reload();
  await expect(page.getByRole("tablist", { name: "Default mode for new threads" }).getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
});

test("returning to a draft after Inbox leaves the keyboard in the composer", async ({ page }) => {
  await openCrew(page, "#/threads/t-done", "crew");
  const composer = page.locator("form.composer textarea:visible");
  await composer.fill("Review the change");
  await page.getByRole("link", { name: /^Inbox/ }).first().press("Enter");
  await expect(page.locator("#main h1.ch-title:visible")).toBeFocused();
  await page.locator('li[data-thread-item="t-done"] a.thread-row').press("Enter");
  await expect(composer).toHaveValue("Review the change");
  await expect(composer).toBeFocused({ timeout: 3000 });
  await page.keyboard.press("End");
  await page.keyboard.type(" today");
  await expect(composer).toHaveValue("Review the change today");
});

async function expectControlFits(control: Locator) {
  await control.click({ trial: true });
  expect(await control.evaluate((el) => {
    const box = el.getBoundingClientRect();
    return box.left >= 0 && box.right <= innerWidth && el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1;
  })).toBe(true);
}

for (const width of [320, 375, 1440]) {
  test(`Direct bot controls fit a long recipient name at ${width}px`, async ({ page }) => {
    const name = "ReleaseReadinessAndAccessibilityReviewerForDesktop";
    await page.setViewportSize({ width, height: 900 });
    await page.route(/\/t-done\/(bots|session)(\?|$)/, async (route) => {
      const response = await route.fetch();
      const data = await response.json();
      for (const bot of data.bots ?? data.workers ?? []) {
        if (bot.bot_id === "build") bot.bot_name = name;
      }
      await route.fulfill({ response, json: data });
    });
    await page.goto("/__mock/scenario/crew-restore-context?to=/%23/threads/t-done");
    const bots = page.getByRole("region", { name: "Delegated bots" });
    await bots.getByRole("button", { name: /Building app/ }).first().click();
    await bots.getByRole("button", { name: /Open .* session · Building app/ }).click();
    const panel = page.getByRole("region", { name: name + " bot session" });
    const direct = panel.getByRole("textbox", { name: "Message " + name, exact: true });
    await expect(direct).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    await panel.getByRole("button", { name: "Ask Chief instead" }).click();
    await expect(panel.getByRole("textbox", { name: "Ask Chief about " + name })).toBeVisible();
    const switchBack = panel.getByRole("button", { name: "Message " + name, exact: true });
    await expectControlFits(switchBack);
    await switchBack.click();
    await direct.fill("Keep this draft");
    await expectControlFits(panel.getByRole("button", { name: "Send — Steer " + name }));

    // The single action changes from Steer to Queue when the draft carries a file.
    const picker = page.waitForEvent("filechooser");
    await panel.getByRole("button", { name: "Attach files" }).click();
    await (await picker).setFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("Review notes") });
    await expectControlFits(panel.getByRole("button", { name: "Queue for " + name }));
    await expect(direct).toHaveValue("Keep this draft");
  });
}
