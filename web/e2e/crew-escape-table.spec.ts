import { expect, test, type Page } from "@playwright/test";

/**
 * #2021: each stacked cell of the escape table repeats its column heading in a `.cx-esc-narrow` label,
 * which the page shows only while the shared 460 px rule in `shared/design.css` hides the header row
 * and each cell's `.cx-esc-wide` content. Two container queries decide the words a person reads, and
 * jsdom resolves neither, so this measures the browser's own resolution at the boundary instead of
 * matching the rules' source text: a source match passes even when the cascade loses to a more
 * specific selector, or when the query never matches at all.
 *
 * `.cx-t14pg` (the page's own surface) is `container-type: inline-size`, so the width the query tests
 * is that element's content box, not the window. The window is walked until the box is the width
 * under test, and the box is asserted, so a layout change cannot silently test another width.
 *
 * The Possible page draws the confirmed escapes' table at every width (`LiveEscapePossible` renders
 * it whatever variant it draws around it), so the stacked state below 640 px is reachable there; the
 * log page swaps the table for cards below 640 px and never reaches the rule.
 */

const SCENARIO = "crew-escapes";
const ROUTE = "#/settings/crew/escapes/possible?repo=p-app";
/** The shared rule's own breakpoint: stacked at 460 px and below, the wide table from 461 px. */
const STACKED = 460;
const WIDE = 461;

/** `.cx-t14pg`'s content box, as `container-type: inline-size` reports it, and the query type it declares. */
async function pageSurface(page: Page) {
  return page.evaluate(() => {
    const surface = document.querySelector(".cx-t14pg");
    if (!(surface instanceof HTMLElement)) throw new Error("no .cx-t14pg");
    const style = getComputedStyle(surface);
    const box = surface.getBoundingClientRect();
    const edge =
      parseFloat(style.paddingLeft) +
      parseFloat(style.paddingRight) +
      parseFloat(style.borderLeftWidth) +
      parseFloat(style.borderRightWidth);
    return { content: box.width - edge, query: style.getPropertyValue("container-type").trim() };
  });
}

/** Opens the table and walks the window until the container query measures `target` px across. */
async function openAtWidth(page: Page, target: number) {
  await page.setViewportSize({ width: 640, height: 900 });
  // Enter the intended deep link on first boot, before the root route can restore another page.
  const to = encodeURIComponent(`/${ROUTE}`);
  await page.goto(`/__mock/scenario/${SCENARIO}?to=${to}`, { waitUntil: "domcontentloaded" });
  await expect(page.locator(".cx-esc-table")).toBeVisible();
  for (let step = 0; step < 8; step += 1) {
    const { content, query } = await pageSurface(page);
    expect(query, "the surface the shared rule queries").toBe("inline-size");
    if (Math.round(content) === target) return;
    const window = page.viewportSize();
    if (!window) throw new Error("no window size");
    await page.setViewportSize({ width: window.width + Math.round(target - content), height: window.height });
    // The page lays itself out again on its own frame: read the box after it.
    await page.evaluate(() => new Promise((settle) => requestAnimationFrame(() => requestAnimationFrame(() => settle(null)))));
  }
  throw new Error(`the page surface never measured ${target} px across`);
}

/**
 * The table's three groups as the browser drew them: a cell counts as drawn only when it is displayed
 * and takes room, so a `display: none` that a later, more specific selector undid is not mistaken for a
 * hidden one. `text` names the cell in a failure.
 */
async function drawnGroups(page: Page) {
  return page.evaluate(() => {
    const group = (selector: string) =>
      [...document.querySelectorAll(selector)].map((node) => {
        const style = getComputedStyle(node);
        const box = node.getBoundingClientRect();
        const shown = style.display !== "none" && style.visibility !== "hidden";
        return { drawn: shown && box.width > 0 && box.height > 0, text: (node.textContent ?? "").trim().slice(0, 40) };
      });
    return {
      header: group(".cx-esc-table > .cx-h"),
      narrow: group(".cx-esc-table .cx-esc-narrow"),
      wide: group(".cx-esc-table .cx-esc-wide"),
    };
  });
}

/** A group is drawn whole or not at all: half a group means the cascade resolved for some cells only. */
function expectDrawn(group: { drawn: boolean; text: string }[], drawn: boolean, what: string) {
  expect(group.length, `${what}s in the table`).toBeGreaterThan(0);
  for (const cell of group) expect(cell.drawn, `${what} "${cell.text}"`).toBe(drawn);
}

test(`the escape table's stacked labels are drawn at ${STACKED} px, where the shared rule hides the header row`, async ({ page }) => {
  await openAtWidth(page, STACKED);
  const groups = await drawnGroups(page);
  expect(groups.header.length, "header cells").toBe(5);
  expect(groups.narrow.length, "stacked-cell labels").toBe(6);
  expect(groups.wide.length, "wide-only cells").toBe(9);
  expectDrawn(groups.header, false, "the header cell");
  expectDrawn(groups.narrow, true, "the stacked label");
  expectDrawn(groups.wide, false, "the wide-only cell");
});

test(`the escape table's stacked labels stand down at ${WIDE} px, one pixel past the breakpoint`, async ({ page }) => {
  await openAtWidth(page, WIDE);
  const groups = await drawnGroups(page);
  expect(groups.header.length, "header cells").toBe(5);
  expect(groups.narrow.length, "stacked-cell labels").toBe(6);
  expect(groups.wide.length, "wide-only cells").toBe(9);
  expectDrawn(groups.header, true, "the header cell");
  expectDrawn(groups.narrow, false, "the stacked label");
  expectDrawn(groups.wide, true, "the wide-only cell");
});
