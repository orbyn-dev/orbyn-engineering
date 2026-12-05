import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * F68: the refused and failed states of the saved views, and the phone sheet, in a real browser against a real `orbynd` with
 * `ORBYN_ISSUES=1` and a stand-in `gh`. `issues-views.spec.ts` runs the happy path; this one runs what it leaves out:
 *
 * - the save form's refusals: an empty name, a name over 40 characters, a name already taken (compared without case) and the
 *   20-view limit, each with Save off and nothing stored;
 * - the browser refusing the write: Save and Delete answer `Views can’t be saved in this browser. Nothing changed.` and the
 *   stored views stay as they were (the write is refused by replacing `Storage.prototype.setItem` in the page, the one thing a
 *   browser's full or blocked storage does);
 * - entries that are not views: each is left out, counted in its own line with Forget it, and Forget it removes only that one;
 *   a stored value that is not a list is never overwritten by a save, and Forget it removes it whole;
 * - the phone: at 390 px the views sit at the top of the Filters sheet and the save form opens in place there.
 *
 * Views live in this browser's localStorage under `orbyn.issues.views` and are never sent to the service.
 */

test.setTimeout(90_000);

const KEY = "orbyn.issues.views";
const PHONE = { width: 390, height: 844 };

let service: Service;

const rows = (page: Page) => page.locator(".iss-rows > li");
const stored = async (page: Page) => JSON.parse((await page.evaluate((key) => window.localStorage.getItem(key), KEY)) ?? "null") as unknown;
const view = (name: string, extra: Record<string, unknown> = {}) => ({ name, state: "open", labels: [], assignee: "any", text: "", sort: "updated", ...extra });

/** Opens the Issues page with `value` already stored as the views (a string is stored as it is, an array as JSON). */
async function openWith(page: Page, value?: unknown) {
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  if (value !== undefined) {
    await page.evaluate(([key, text]) => window.localStorage.setItem(key!, text!), [KEY, typeof value === "string" ? value : JSON.stringify(value)]);
    await page.reload();
  } else {
    await page.evaluate((key) => window.localStorage.removeItem(key), KEY);
    await page.reload();
  }
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(rows(page)).toHaveCount(2, { timeout: 30_000 });
}

/** Filters the list by the label bug, so there is something to save. */
async function filterByBug(page: Page) {
  const box = page.getByRole("search").getByRole("searchbox", { name: "Search issues" });
  await box.fill("label:bug");
  await box.press("Enter");
  await expect(rows(page)).toHaveCount(1);
}

/** Opens the Views menu; a menu just dismissed finishes closing a moment later, so a click can land on it still open. */
async function openViews(page: Page, name: string | RegExp = "Views") {
  const menu = page.getByRole("dialog", { name: "Views" });
  await expect(async () => {
    if (!(await menu.isVisible())) await page.getByRole("button", { name, exact: typeof name === "string" }).click();
    await expect(menu).toBeVisible({ timeout: 1500 });
  }).toPass({ timeout: 15_000 });
  return menu;
}

/** The browser refuses every write of the views key from now on, as a full or blocked store would. */
const refuseWrites = (page: Page) =>
  page.evaluate((key) => {
    const original = Storage.prototype.setItem;
    Storage.prototype.setItem = function (name: string, value: string) {
      if (name === key) throw new DOMException("The quota has been exceeded.", "QuotaExceededError");
      return original.call(this, name, value);
    };
  }, KEY);

/** A click sent to the element itself: the 20-row menu is taller than the page and keeps resizing, so Playwright never finds its buttons stable. */
const tap = (locator: Locator) => locator.dispatchEvent("click");

const saveFormOf = (page: Page) => page.getByLabel("Save current filters");
const nameField = (form: Locator) => form.getByLabel("Name");
const saveButton = (form: Locator) => form.getByRole("button", { name: "Save", exact: true });

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true, fakeEngines: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterAll(() => service.stop());

test.describe("at desktop width", () => {
  test.beforeEach(async ({ page }) => {
    await page.setViewportSize({ width: 1500, height: 1000 });
  });

  test("the save form refuses an empty name, a long name and a taken name, and Save stays off with nothing stored", async ({ page }) => {
    await openWith(page, [view("Open bugs", { labels: ["bug"] })]);
    await filterByBug(page);
    const menu = await openViews(page);
    await menu.getByRole("button", { name: "Save current filters…" }).click();
    const form = saveFormOf(page);
    const name = nameField(form);
    // Nothing typed yet: the empty name is not said, but Save is off.
    await expect(saveButton(form)).toBeDisabled();
    await expect(form.getByRole("alert")).toHaveCount(0);
    // Typed and removed again: it is said now.
    await name.fill("x");
    await expect(saveButton(form)).toBeEnabled();
    await name.fill("");
    await expect(form.getByRole("alert")).toHaveText("The name cannot be empty.");
    await expect(saveButton(form)).toBeDisabled();
    await name.fill("   ");
    await expect(form.getByRole("alert")).toHaveText("The name cannot be empty.");
    // 41 characters is one too many; 40 is allowed.
    await name.fill("n".repeat(41));
    await expect(form.getByRole("alert")).toHaveText("The name is over 40 characters.");
    await expect(saveButton(form)).toBeDisabled();
    await expect(name).toHaveAttribute("aria-invalid", "true");
    // A taken name, compared without case and around spaces.
    await name.fill(" open BUGS ");
    await expect(form.getByRole("alert")).toHaveText("A view with this name already exists.");
    await expect(saveButton(form)).toBeDisabled();
    // Nothing was written by any of that.
    expect(await stored(page)).toEqual([view("Open bugs", { labels: ["bug"] })]);

    // A free name of exactly 40 characters saves, and the form closes on it.
    const forty = "m".repeat(40);
    await name.fill(forty);
    await expect(form.getByRole("alert")).toHaveCount(0);
    await saveButton(form).click();
    await expect(page.getByRole("button", { name: `Views: ${forty}`, exact: true })).toBeVisible();
    expect(await stored(page)).toEqual([view("Open bugs", { labels: ["bug"] }), view(forty, { labels: ["bug"] })]);
  });

  test("with 20 saved views the save form says so at once, and Save is off", async ({ page }) => {
    const twenty = Array.from({ length: 20 }, (_, index) => view(`View ${index + 1}`, { text: `word${index + 1}` }));
    await openWith(page, twenty);
    await filterByBug(page);
    const menu = await openViews(page);
    await expect(menu.getByRole("button", { name: /^View \d+$/ })).toHaveCount(20);
    await tap(menu.getByRole("button", { name: "Save current filters…" }));
    const form = saveFormOf(page);
    await expect(form.getByRole("alert")).toHaveText("You have 20 saved views. Delete one to save another.");
    await nameField(form).fill("A twenty first");
    await expect(saveButton(form)).toBeDisabled();
    await expect(form.getByRole("alert")).toHaveText("You have 20 saved views. Delete one to save another.");
    expect(await stored(page)).toEqual(twenty);
    // Cancel returns to the list; deleting one view lifts the limit and the same save then works.
    await tap(form.getByRole("button", { name: "Cancel", exact: true }));
    await tap(menu.getByRole("button", { name: "More actions for View 20" }));
    await tap(menu.getByRole("menuitem", { name: "Delete" }));
    await tap(menu.getByRole("button", { name: "Delete", exact: true }));
    await expect(menu.getByRole("button", { name: /^View \d+$/ })).toHaveCount(19);
    await tap(menu.getByRole("button", { name: "Save current filters…" }));
    await expect(saveFormOf(page).getByRole("alert")).toHaveCount(0);
    await nameField(saveFormOf(page)).fill("A twenty first");
    await saveButton(saveFormOf(page)).click();
    const after = (await stored(page)) as Array<{ name: string }>;
    expect(after).toHaveLength(20);
    expect(after.at(-1)?.name).toBe("A twenty first");
    expect(after.some((one) => one.name === "View 20")).toBe(false);
  });

  test("a browser that refuses the write answers Save and Delete with one sentence, and the stored views stay as they were", async ({ page }) => {
    const before = [view("Keep me", { labels: ["docs"] })];
    await openWith(page, before);
    await filterByBug(page);
    await refuseWrites(page);

    // Save: the form stays open with the sentence, nothing is applied and nothing is stored.
    let menu = await openViews(page);
    await menu.getByRole("button", { name: "Save current filters…" }).click();
    const form = saveFormOf(page);
    await nameField(form).fill("Will not save");
    await saveButton(form).click();
    await expect(form.getByRole("alert")).toHaveText("Views can’t be saved in this browser. Nothing changed.");
    await expect(page.getByRole("button", { name: "Views", exact: true })).toBeVisible();
    expect(await stored(page)).toEqual(before);

    // Delete: the question stays with the same sentence, and the view is still stored.
    await form.getByRole("button", { name: "Cancel", exact: true }).click();
    menu = page.getByRole("dialog", { name: "Views" });
    await menu.getByRole("button", { name: "More actions for Keep me" }).click();
    await menu.getByRole("menuitem", { name: "Delete" }).click();
    await menu.getByRole("button", { name: "Delete", exact: true }).click();
    await expect(menu.getByRole("alert")).toHaveText("Views can’t be saved in this browser. Nothing changed.");
    expect(await stored(page)).toEqual(before);
    await expect(menu.getByText("Delete “Keep me”?")).toBeVisible();
  });

  test("entries that are not views are left out and counted, and Forget it removes only the one it names", async ({ page }) => {
    const good = view("Good one", { labels: ["bug"] });
    // Index 1 has no name, index 2 is not an object, index 3 repeats a name already taken at index 0.
    const stray = { name: "", state: "open" };
    await openWith(page, [good, stray, "junk", view("good ONE")]);
    const menu = await openViews(page);
    await expect(menu.getByRole("button", { name: "Good one", exact: true })).toBeVisible();
    await expect(menu.getByRole("button", { name: /^good one$/i })).toHaveCount(1);
    const lost = menu.getByRole("status").filter({ hasText: "1 saved view couldn’t be read and was left out." });
    await expect(lost).toHaveCount(3);

    // Forgetting the first one leaves the other two entries and the good view in storage.
    await lost.first().getByRole("button", { name: "Forget it" }).click();
    await expect(lost).toHaveCount(2);
    expect(await stored(page)).toEqual([good, "junk", view("good ONE")]);
    await lost.first().getByRole("button", { name: "Forget it" }).click();
    await lost.first().getByRole("button", { name: "Forget it" }).click();
    await expect(lost).toHaveCount(0);
    expect(await stored(page)).toEqual([good]);
    await expect(menu.getByRole("button", { name: "Good one", exact: true })).toBeVisible();
  });

  test("a stored value that is not a list is never overwritten by a save, and Forget it removes it", async ({ page }) => {
    await openWith(page, '{"not":"a list"}');
    await filterByBug(page);
    const menu = await openViews(page);
    await expect(menu.getByText("No saved views yet.")).toBeVisible();
    await expect(menu.getByRole("status").filter({ hasText: "1 saved view couldn’t be read and was left out." })).toHaveCount(1);

    await menu.getByRole("button", { name: "Save current filters…" }).click();
    const form = saveFormOf(page);
    await nameField(form).fill("Over it");
    await saveButton(form).click();
    await expect(form.getByRole("alert")).toHaveText("Views can’t be saved in this browser. Nothing changed.");
    expect(await stored(page)).toEqual({ not: "a list" });

    await form.getByRole("button", { name: "Cancel", exact: true }).click();
    await menu.getByRole("button", { name: "Forget it" }).click();
    await expect(menu.getByRole("status")).toHaveCount(0);
    expect(await page.evaluate((key) => window.localStorage.getItem(key), KEY)).toBeNull();
    // With the key gone the same save works.
    await menu.getByRole("button", { name: "Save current filters…" }).click();
    await nameField(saveFormOf(page)).fill("Over it");
    await saveButton(saveFormOf(page)).click();
    expect(await stored(page)).toEqual([view("Over it", { labels: ["bug"] })]);
  });
});

test("on a phone the views sit at the top of the Filters sheet and the save form opens in place there", async ({ page }) => {
  await page.setViewportSize(PHONE);
  await openWith(page);
  // There is no Views button of its own on a phone.
  await expect(page.getByRole("button", { name: /^Views/ })).toHaveCount(0);
  await filterByBug(page);

  await page.getByRole("button", { name: /^Filters/ }).click();
  const sheet = page.getByRole("dialog", { name: "Filters" });
  await expect(sheet).toBeVisible();
  await expect(sheet).toHaveAttribute("aria-modal", "true");
  // The views come first in the sheet, before the Tracker and Labels groups.
  await expect(sheet.getByText("No saved views yet.")).toBeVisible();
  const order = await sheet.evaluate((element) => {
    const at = (text: string) => (element.textContent ?? "").indexOf(text);
    return { views: at("No saved views yet."), labels: at("Labels") };
  });
  expect(order.views).toBeGreaterThanOrEqual(0);
  expect(order.views).toBeLessThan(order.labels);

  // The save form opens inside the same sheet: there is still one dialog, and the form is within it and the screen.
  await sheet.getByRole("button", { name: "Save current filters…" }).click();
  const form = sheet.getByLabel("Save current filters");
  await expect(form).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(1);
  await expect(form.getByText("Open · label bug · sort Updated")).toBeVisible();
  const box = await form.boundingBox();
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(PHONE.width);
  await nameField(form).fill("x".repeat(41));
  await expect(form.getByRole("alert")).toHaveText("The name is over 40 characters.");
  await expect(saveButton(form)).toBeDisabled();
  await nameField(form).fill("Phone bugs");
  await saveButton(form).click();
  await expect(sheet).toBeHidden();
  expect(await stored(page)).toEqual([view("Phone bugs", { labels: ["bug"] })]);

  // Reopened, the view is listed and marked as the applied one; clearing the filter and choosing it brings the filter back.
  await page.getByRole("button", { name: "Remove label:bug" }).click();
  await expect(rows(page)).toHaveCount(2);
  await page.getByRole("button", { name: /^Filters/ }).click();
  const again = page.getByRole("dialog", { name: "Filters" });
  await again.getByRole("button", { name: "Phone bugs", exact: true }).click();
  await expect(again).toBeHidden();
  await expect(rows(page)).toHaveCount(1);
  await expect(rows(page).first()).toContainText("Retry the queue");
  await page.getByRole("button", { name: /^Filters/ }).click();
  await expect(page.getByRole("dialog", { name: "Filters" }).getByRole("button", { name: "Phone bugs", exact: true })).toHaveAttribute("aria-pressed", "true");
  const widths = await page.locator("html").evaluate((element) => ({ scroll: element.scrollWidth, client: element.clientWidth }));
  expect(widths.scroll).toBeLessThanOrEqual(widths.client);
});
