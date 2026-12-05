import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * F68: saved views of the Issues list in a real browser against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh`.
 * Views live in this browser's localStorage under `orbyn.issues.views` and are never sent to the service: the test saves a
 * view from a label filter, reloads and applies it, edits and updates it, renames it, deletes it, and watches every request
 * to prove none carries a view.
 */

test.setTimeout(60_000);

let service: Service;

const rows = (page: Page) => page.locator(".iss-rows > li");
const stored = (page: Page) => page.evaluate(() => window.localStorage.getItem("orbyn.issues.views"));


/** Opens the Views menu. A menu that was just dismissed finishes closing a moment later, so a click can land on it still open. */
async function openViews(page: Page, name: string | RegExp) {
  const menu = page.getByRole("dialog", { name: "Views" });
  await expect(async () => {
    if (!(await menu.isVisible())) await page.getByRole("button", { name, exact: true }).click();
    await expect(menu).toBeVisible({ timeout: 1500 });
  }).toPass({ timeout: 15_000 });
  return menu;
}

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true, fakeEngines: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterAll(() => service.stop());

test("a saved view stores the filters in this browser, applies after a reload, updates, renames and deletes, and the service never sees it", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 1000 });
  const sent: string[] = [];
  page.on("request", (request) => {
    sent.push(`${request.method()} ${request.url()} ${request.postData() ?? ""}`);
  });
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(rows(page)).toHaveCount(2);

  // Empty: nothing stored, nothing to save with the default filters.
  let menu = await openViews(page, "Views");
  await expect(menu.getByText("No saved views yet.")).toBeVisible();
  await expect(menu.getByRole("button", { name: "Save current filters…" })).toBeDisabled();
  await expect(menu.getByText("Nothing to save: no filters set and the default sort.")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();

  // Filter by the label bug (one row), then save it as a view.
  const box = page.getByRole("search").getByRole("searchbox", { name: "Search issues" });
  await box.fill("label:bug");
  await box.press("Enter");
  await expect(rows(page)).toHaveCount(1);
  menu = await openViews(page, "Views");
  await menu.getByRole("button", { name: "Save current filters…" }).click();
  const form = page.getByLabel("Save current filters");
  await expect(form.getByText("Open · label bug · sort Updated")).toBeVisible();
  await form.getByLabel("Name").fill("Open bugs");
  await form.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("button", { name: "Views: Open bugs" })).toBeVisible();
  const saved = JSON.parse((await stored(page)) ?? "null") as Array<Record<string, unknown>>;
  expect(saved).toEqual([{ name: "Open bugs", state: "open", labels: ["bug"], assignee: "any", text: "", sort: "updated" }]);
  expect(saved[0]).not.toHaveProperty("tracker");

  // Reload: the view is still there, the list is unfiltered again, and choosing the view brings the filter back.
  await page.goto(`${service.page}#/issues`);
  await page.reload();
  await expect(rows(page)).toHaveCount(2, { timeout: 30_000 });
  menu = await openViews(page, "Views");
  await menu.getByRole("button", { name: "Open bugs", exact: true }).click();
  await expect(rows(page)).toHaveCount(1);
  await expect(rows(page).first()).toContainText("Retry the queue");
  await expect(page.getByRole("button", { name: "Views: Open bugs" })).toBeVisible();

  // Removing the chip edits the view; Update this view stores the new filters (here: none, with the Created sort).
  await page.getByRole("button", { name: "Remove label:bug" }).click();
  await expect(rows(page)).toHaveCount(2);
  await expect(page.getByRole("button", { name: "Views: Open bugs, edited" })).toBeVisible();
  menu = await openViews(page, "Views: Open bugs, edited");
  await expect(menu.getByRole("button", { name: "Save as new view…" })).toBeVisible();
  await menu.getByRole("button", { name: "Update this view" }).click();
  await expect(menu).toBeHidden();
  await expect(page.getByRole("button", { name: "Views: Open bugs" })).toBeVisible();
  expect(JSON.parse((await stored(page)) ?? "null")).toEqual([{ name: "Open bugs", state: "open", labels: [], assignee: "any", text: "", sort: "updated" }]);

  // Rename, then delete after the question.
  menu = await openViews(page, "Views: Open bugs");
  await menu.getByRole("button", { name: "More actions for Open bugs" }).click();
  await menu.getByRole("menuitem", { name: "Rename" }).click();
  await menu.getByLabel("Name").fill("Everything open");
  await menu.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("button", { name: "Views: Everything open" })).toBeVisible();
  // A rename leaves the menu open on its list.
  await expect(menu.getByRole("button", { name: "Everything open", exact: true })).toBeVisible();
  await menu.getByRole("button", { name: "More actions for Everything open" }).click();
  await menu.getByRole("menuitem", { name: "Delete" }).click();
  await expect(menu.getByText("Delete “Everything open”?")).toBeVisible();
  await menu.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(menu.getByText("No saved views yet.")).toBeVisible();
  expect(JSON.parse((await stored(page)) ?? "null")).toEqual([]);
  await expect(rows(page)).toHaveCount(2);

  // Nothing about a view reached the service: no /api request carried the name, the storage key or a views route.
  const toService = sent.filter((line) => line.includes("/api/"));
  expect(toService.length).toBeGreaterThan(0);
  expect(toService.filter((line) => /Open bugs|Everything open|orbyn\.issues\.views|\/views/.test(line))).toEqual([]);
});
