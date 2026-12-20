import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * Two design frames at a 640 px window, measured in a real layout (unlike jsdom tests that
 * fake widths):
 *
 * - block-narrow: a command block list narrower than 480 px (the list, not the window) always shows its actions and hides
 *   Collapse (`@container cb (width < 480px)` in commandBlocks.css); a wider list shows them on hover only. The list is drawn
 *   by the dev-only page `#/preview/command-blocks`, which runs the real CommandBlocks over the mock blocks client, because the
 *   mock service keeps no shell and its terminals carry no blocks.
 * - textgen-project-own-narrow: Settings > Threads > Text generators, a row the project sets for itself.
 */

const WIDTH = 640;
const HEIGHT = 720;

type Box = { x: number; y: number; width: number; height: number };

async function boxOf(locator: Locator): Promise<Box> {
  const box = await locator.boundingBox();
  expect(box, "the element has a box").not.toBeNull();
  return box!;
}

/** The box lies inside the window, with a pixel of rounding room. */
function expectInsideWindow(box: Box, label: string, vertical = true) {
  expect(box.x, `${label}: left edge`).toBeGreaterThanOrEqual(-1);
  expect(box.x + box.width, `${label}: right edge`).toBeLessThanOrEqual(WIDTH + 1);
  if (!vertical) return; // a page or list that scrolls down may hold content below the window
  expect(box.y, `${label}: top edge`).toBeGreaterThanOrEqual(-1);
  expect(box.y + box.height, `${label}: bottom edge`).toBeLessThanOrEqual(HEIGHT + 1);
}

/** The inner box lies inside the outer one, with a pixel of rounding room. */
function expectInside(inner: Box, outer: Box, label: string, vertical = true) {
  expect(inner.x, `${label}: left edge`).toBeGreaterThanOrEqual(outer.x - 1);
  expect(inner.x + inner.width, `${label}: right edge`).toBeLessThanOrEqual(outer.x + outer.width + 1);
  if (!vertical) return; // the list scrolls down, so a block may sit below its visible box
  expect(inner.y, `${label}: top edge`).toBeGreaterThanOrEqual(outer.y - 1);
  expect(inner.y + inner.height, `${label}: bottom edge`).toBeLessThanOrEqual(outer.y + outer.height + 1);
}

/** The page itself never scrolls sideways. */
async function expectNoPageScroll(page: Page) {
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1)).toBe(true);
}

const opacityOf = (locator: Locator) => locator.evaluate((element) => Number(getComputedStyle(element).opacity));

test("block-narrow: a command block list under 480 px shows its actions, drops Collapse and cuts the command, in a 640 px window", async ({ page }) => {
  await page.setViewportSize({ width: WIDTH, height: HEIGHT });
  await page.emulateMedia({ reducedMotion: "reduce" });

  // The narrow drawer of the preview is 400 px wide, so its list is under 480 px inside a window that is wider than that.
  await page.goto("/#/preview/command-blocks?narrow", { waitUntil: "domcontentloaded" });
  const git = page.getByRole("group", { name: "Command git status" });
  await expect(git).toBeVisible();
  const list = page.locator(".cb-list");
  const listWidth = await list.evaluate((element) => element.clientWidth);
  expect(listWidth).toBeGreaterThan(0);
  expect(listWidth).toBeLessThan(480);
  expect(await page.evaluate(() => window.innerWidth)).toBe(WIDTH);
  await expectNoPageScroll(page);
  expect(await list.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);

  const blocks = page.locator(".cb-block");
  expect(await blocks.count()).toBeGreaterThanOrEqual(3);
  // Each preview card loads its output separately. Earlier cards grow and move the later ones.
  await expect(blocks.locator(".cb-out")).toHaveCount(await blocks.count());
  for (let at = 0; at < (await blocks.count()); at++) {
    const block = blocks.nth(at);
    const label = `block ${at}`;
    const blockBox = await boxOf(block);
    expectInside(blockBox, await boxOf(list), `${label} in the list`, false);

    // Nothing is hidden behind a hover: the actions are drawn at full opacity with no pointer over the block.
    const toolbar = block.getByRole("toolbar", { name: "Block actions" });
    await expect.poll(() => opacityOf(toolbar), { message: `${label}: actions shown without hover` }).toBe(1);
    // Collapse moves into More: the chevron has no box at all.
    const fold = block.locator(".cb-fold");
    expect(await fold.evaluate((element) => getComputedStyle(element).display)).toBe("none");

    // Every icon that remains is a real button inside the card.
    for (const name of ["Copy output", "Run again", "Filter output", "Find in output", "More"]) {
      const button = block.getByRole("button", { name, exact: true });
      await expect(button, `${label}: ${name}`).toBeVisible();
      expectInside(await boxOf(button), blockBox, `${label}: ${name}`);
    }

    // The header is one line: mark, command, meta and actions sit side by side without overlap, and the command is cut, not wrapped.
    const head = block.locator(".cb-head");
    const headBox = await boxOf(head);
    const cmd = block.locator(".cb-cmd");
    const meta = block.locator(".cb-meta");
    const cmdBox = await boxOf(cmd);
    const metaBox = await boxOf(meta);
    const actsBox = await boxOf(toolbar);
    expectInside(cmdBox, headBox, `${label}: command`);
    expectInside(metaBox, headBox, `${label}: meta`);
    expectInside(actsBox, headBox, `${label}: actions`);
    expect(cmdBox.x + cmdBox.width, `${label}: command ends before the meta`).toBeLessThanOrEqual(metaBox.x + 1);
    expect(metaBox.x + metaBox.width, `${label}: meta ends before the actions`).toBeLessThanOrEqual(actsBox.x + 1);
    const style = await cmd.evaluate((element) => {
      const computed = getComputedStyle(element);
      return { whiteSpace: computed.whiteSpace, textOverflow: computed.textOverflow, overflow: computed.overflow, lineHeight: parseFloat(computed.lineHeight) || 0 };
    });
    expect(style.whiteSpace).toBe("nowrap");
    expect(style.textOverflow).toBe("ellipsis");
    expect(style.overflow).toBe("hidden");
    expect(cmdBox.height, `${label}: command is one line`).toBeLessThanOrEqual(Math.max(style.lineHeight, 20) * 1.5);
    // The meta keeps the exit code and the time.
    await expect(meta).toContainText(/exit \d+/);
  }

  // The long hostile command is the one that cannot fit beside five icons at this width: it is cut with an ellipsis.
  const long = page.getByRole("group", { name: /^Command echo / }).locator(".cb-cmd");
  expect(await long.evaluate((element) => element.scrollWidth > element.clientWidth + 1)).toBe(true);

  // The same window with a list of 480 px or more keeps the hover rule and the Collapse chevron.
  await page.goto("/#/preview/command-blocks", { waitUntil: "domcontentloaded" });
  await page.reload({ waitUntil: "domcontentloaded" });
  const wideGit = page.getByRole("group", { name: "Command git status" });
  await expect(wideGit).toBeVisible();
  expect(await page.locator(".cb-list").evaluate((element) => element.clientWidth)).toBeGreaterThanOrEqual(480);
  await expectNoPageScroll(page);
  const wideActs = wideGit.getByRole("toolbar", { name: "Block actions" });
  await expect.poll(() => opacityOf(wideActs)).toBe(0);
  expect(await wideGit.locator(".cb-fold").evaluate((element) => getComputedStyle(element).display)).not.toBe("none");
  await wideGit.hover();
  await expect.poll(() => opacityOf(wideActs)).toBe(1);
});

test("textgen-project-own-narrow: a project's own text generator row keeps its text, layer icon and model button inside a 640 px window", async ({ page }) => {
  await page.setViewportSize({ width: WIDTH, height: HEIGHT });
  // The default scenario gives the first project (p-app) its own Codex choice; that project's scope is the one in the hash.
  await page.goto("/__mock/scenario/default", { waitUntil: "domcontentloaded" });
  await page.goto("/#/settings/threads?project=mock:p-app&checkout=p-app", { waitUntil: "domcontentloaded" });

  await expect(page.getByRole("heading", { name: "Text generators" })).toBeVisible();
  const picker = page.getByRole("group", { name: "Provider and model picker" });
  const provider = picker.getByRole("button", { name: "Text generator provider" });
  const model = picker.getByRole("button", { name: "Text generator model" });
  await expect(provider).toHaveText("Codex");
  await expect(model).toHaveText("GPT-5.2 Codex");
  await picker.scrollIntoViewIfNeeded();
  const pickerBox = await boxOf(picker);
  expectInsideWindow(pickerBox, "unified picker");
  const providerBox = await boxOf(provider);
  const modelBox = await boxOf(model);
  expectInside(providerBox, pickerBox, "provider");
  expectInside(modelBox, pickerBox, "model");
  expect(modelBox.x >= providerBox.x + providerBox.width - 1 || modelBox.y >= providerBox.y + providerBox.height - 1,
    "provider and model do not overlap").toBe(true);
  for (const button of [provider, model]) {
    expect(await button.locator(".native-select-value").evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
      "the selected value is readable").toBe(true);
  }
  await model.click();
  const choices = page.getByRole("listbox", { name: "Text generator model" });
  await expect(choices.getByRole("option", { name: "Automatic" })).toBeVisible();
  await expect(choices.getByRole("option", { name: "GPT-5.2 Codex", exact: true, selected: true })).toBeVisible();
  await expect(choices.getByRole("option", { name: /GPT-5.2 Codex Max/ })).toBeVisible();
  expectInsideWindow(await boxOf(choices), "unified model choices");
  await expectNoPageScroll(page);
  await page.keyboard.press("Escape");
  await expect(choices).toBeHidden();

  // Project attribution lives on the individual override, behind a collapsed disclosure.
  const overrides = page.getByRole("button", { name: "Per-provider overrides" });
  await expect(overrides).toHaveAttribute("aria-expanded", "false");
  await overrides.click();
  await expect(overrides).toHaveAttribute("aria-expanded", "true");
  const row = page.locator(".text-generators .setting-line").filter({ has: page.locator(".setting-line-title", { hasText: /^Codex$/ }) });
  await expect(row).toBeVisible();
  const icon = row.getByRole("img", { name: "Set for this project" });
  await expect(icon).toBeVisible();
  const trigger = row.getByRole("button", { name: "GPT-5.2 Codex", exact: true });
  await expect(trigger).toBeVisible();
  await expectNoPageScroll(page);

  const rowBox = await boxOf(row);
  const textBox = await boxOf(row.locator(".setting-line-text"));
  const controlBox = await boxOf(row.locator(".setting-line-control"));
  const iconBox = await boxOf(icon);
  const triggerBox = await boxOf(trigger);
  expectInsideWindow(rowBox, "row", false);
  // Nothing is cut: text, icon and control all sit inside the row, and the text keeps a real column.
  expectInside(textBox, rowBox, "text");
  expectInside(controlBox, rowBox, "control");
  expectInside(iconBox, controlBox, "icon in the control");
  expectInside(triggerBox, controlBox, "model button in the control");
  expect(textBox.width, "the text keeps its column").toBeGreaterThanOrEqual(120);
  // The icon and the model button wrap together: they share one line of the row.
  expect(Math.abs(iconBox.y + iconBox.height / 2 - (triggerBox.y + triggerBox.height / 2)), "icon and button share a line").toBeLessThanOrEqual(triggerBox.height / 2);
  // The control either sits beside the text or wraps under it as a whole, never across it.
  const beside = controlBox.x >= textBox.x + textBox.width - 1;
  const under = controlBox.y >= textBox.y + textBox.height - 1;
  expect(beside || under, "the control does not overlap the text").toBe(true);
  // The row's title and description are not clipped, and the model label is not cut inside its button.
  for (const part of [".setting-line-title", ".setting-line-desc"]) {
    const text = row.locator(part);
    expect(await text.evaluate((element) => element.scrollWidth <= element.clientWidth + 1), `${part} is not cut`).toBe(true);
  }
  expect(await trigger.evaluate((element) => element.scrollWidth <= element.clientWidth + 1), "the model button's label is not cut").toBe(true);

  // The settings page scrolls inside itself, not sideways.
  expect(await page.locator(".settings-main").evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);

  // The model menu opens from the button and stays in the window with its choices readable.
  await trigger.click();
  const menu = page.getByRole("menu", { name: "Text generator model" });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Automatic" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "GPT-5.2 Codex Max" })).toBeVisible();
  expectInsideWindow(await boxOf(menu), "model menu");
  await expectNoPageScroll(page);
});
