import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { setViewportWidth } from "../../../test-support";
import { IssuesPage } from "./IssuesPage";
import { setIssuesApi } from "../api";
import { VIEWS_KEY, type SavedView } from "../model/views";

beforeEach(() => { window.location.hash = "#/issues"; window.localStorage.removeItem(VIEWS_KEY); });
afterEach(() => { setIssuesApi(null); window.location.hash = ""; window.localStorage.removeItem(VIEWS_KEY); vi.restoreAllMocks(); vi.stubGlobal("__ORBYN_PREVIEWS__", true); });

const view = (name: string, extra: Partial<SavedView> = {}): SavedView => ({ name, state: "open", labels: [], assignee: "any", text: "", sort: "updated", ...extra });
const seed = (...views: unknown[]) => window.localStorage.setItem(VIEWS_KEY, JSON.stringify(views));
const stored = () => JSON.parse(window.localStorage.getItem(VIEWS_KEY) ?? "[]") as unknown[];
const rows = () => document.querySelectorAll(".iss-rows > li");

/** A closed popover leaves after its exit; clicking its button before then would toggle it shut. */
const gone = () => waitFor(() => expect(document.querySelector("[role=dialog]")).toBeNull());

async function open(label: string | RegExp = /^Views/) {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  const sort = await screen.findByRole("button", { name: "Sort: Updated" });
  await waitFor(() => expect(sort).toBeEnabled());
  const openMenu = async () => {
    await gone();
    await user.click(screen.getByRole("button", { name: label }));
    return within(await screen.findByRole("dialog", { name: "Views" }));
  };
  return { user, openMenu };
}

it("issues-views-empty: the menu says there are no saved views and Save is off with the reason while there is nothing to save", async () => {
  const { user, openMenu } = await open();
  const menu = await openMenu();
  expect(menu.getByText("No saved views yet.")).toBeVisible();
  expect(menu.getByRole("button", { name: "Save current filters…" })).toBeDisabled();
  expect(menu.getByText("Nothing to save: no filters set and the default sort.")).toBeVisible();
  await user.keyboard("{Escape}");
  // A tab other than Open is something to save.
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  const again = await openMenu();
  expect(again.getByRole("button", { name: "Save current filters…" })).toBeEnabled();
  expect(again.queryByText(/Nothing to save/)).toBeNull();
});

it("issues-views-empty: a sort other than Updated counts as something to save", async () => {
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Sort: Updated" }));
  await user.click(await screen.findByRole("menuitem", { name: "Created" }));
  await screen.findByRole("button", { name: "Sort: Created" });
  expect((await openMenu()).getByRole("button", { name: "Save current filters…" })).toBeEnabled();
});

it("issues-views-save: Save adds the view, stores the filters and not the tracker, and the control then reads its name", async () => {
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  await user.type(screen.getByRole("searchbox", { name: "Search issues" }), "label:bug{Enter}");
  await gone();
  await user.click(screen.getByRole("button", { name: /^Tracker/ }));
  await user.click(within(await screen.findByRole("dialog", { name: "Tracker" })).getByRole("button", { name: /GitHub/ }));
  await user.keyboard("{Escape}");
  const menu = await openMenu();
  await user.click(menu.getByRole("button", { name: "Save current filters…" }));
  expect(screen.getByText("Closed · label bug · sort Updated")).toBeVisible();
  await user.type(screen.getByRole("textbox", { name: "Name" }), "  Old bugs ");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("button", { name: "Views: Old bugs" })).toBeVisible();
  expect(stored()).toEqual([{ name: "Old bugs", state: "closed", labels: ["bug"], assignee: "any", text: "", sort: "updated" }]);
});

it("issues-views-save-refused: a name that is taken (ignoring case), empty or over 40 characters is said in one sentence and Save stays off", async () => {
  seed(view("My open bugs"));
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  await user.click((await openMenu()).getByRole("button", { name: "Save current filters…" }));
  const save = screen.getByRole("button", { name: "Save" });
  expect(save).toBeDisabled();
  expect(screen.queryByRole("alert")).toBeNull();
  const field = screen.getByRole("textbox", { name: "Name" });
  await user.type(field, "my OPEN bugs");
  expect(screen.getByRole("alert")).toHaveTextContent("A view with this name already exists.");
  expect(save).toBeDisabled();
  await user.clear(field);
  expect(screen.getByRole("alert")).toHaveTextContent("The name cannot be empty.");
  expect(save).toBeDisabled();
  await user.type(field, "x".repeat(41));
  expect(screen.getByRole("alert")).toHaveTextContent("The name is over 40 characters.");
  expect(save).toBeDisabled();
  await user.clear(field);
  await user.type(field, "x".repeat(40));
  expect(screen.queryByRole("alert")).toBeNull();
  expect(save).toBeEnabled();
});

it("issues-views-save-refused: at 20 views the form stays open with the limit sentence and Save off", async () => {
  seed(...Array.from({ length: 20 }, (_, index) => view(`View ${index + 1}`)));
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  await user.click((await openMenu()).getByRole("button", { name: "Save current filters…" }));
  expect(screen.getByRole("alert")).toHaveTextContent("You have 20 saved views. Delete one to save another.");
  await user.type(screen.getByRole("textbox", { name: "Name" }), "One more");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  expect(stored()).toHaveLength(20);
});

it("issues-views-menu: choosing a row sets the tab, label, assignee, search and sort, keeps the tracker, and the list follows", async () => {
  seed(view("Mine, newest", { state: "all", labels: ["bug"], assignee: "me", text: "login", sort: "created" }), view("Anything"));
  const { user, openMenu } = await open();
  const menu = await openMenu();
  expect(menu.getByText("All · label bug · assigned to me · “login” · sort Created")).toBeVisible();
  expect(menu.getByText("Open · sort Updated")).toBeVisible();
  await user.click(menu.getByRole("button", { name: "Mine, newest" }));
  expect(await screen.findByRole("button", { name: "Views: Mine, newest" })).toBeVisible();
  expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("searchbox", { name: "Search issues" })).toHaveValue("login");
  expect(screen.getByRole("button", { name: "Sort: Created" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove label:bug" })).toBeVisible();
  expect(screen.getByRole("button", { name: /^Tracker: All trackers/ })).toBeVisible();
  expect((await openMenu()).getByRole("button", { name: "Mine, newest" })).toHaveAttribute("aria-pressed", "true");
});

it("issues-views-applied: removing a chip marks the view edited, and the menu offers Update this view and Save as new view", async () => {
  seed(view("My bugs", { labels: ["bug"], assignee: "me" }));
  const { user, openMenu } = await open();
  await user.click((await openMenu()).getByRole("button", { name: "My bugs" }));
  await screen.findByRole("button", { name: "Views: My bugs" });
  await user.click(screen.getByRole("button", { name: "Remove Assigned to me" }));
  expect(await screen.findByRole("button", { name: "Views: My bugs, edited" })).toHaveTextContent("My bugs· edited");
  const menu = await openMenu();
  expect(menu.getByRole("button", { name: "Save as new view…" })).toBeVisible();
  await user.click(menu.getByRole("button", { name: "Update this view" }));
  expect(await screen.findByRole("button", { name: "Views: My bugs" })).toBeVisible();
  expect(stored()).toEqual([view("My bugs", { labels: ["bug"] })]);
});

it("issues-views-applied: Save as new view opens the name form, and changing the tracker does not mark the view edited", async () => {
  seed(view("Everything"));
  const { user, openMenu } = await open();
  await user.click((await openMenu()).getByRole("button", { name: "Everything" }));
  await screen.findByRole("button", { name: "Views: Everything" });
  await gone();
  await user.click(screen.getByRole("button", { name: /^Tracker/ }));
  await user.click(within(await screen.findByRole("dialog", { name: "Tracker" })).getByRole("button", { name: /Linear/ }));
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Views: Everything" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Closed 0" }));
  await user.click((await openMenu()).getByRole("button", { name: "Save as new view…" }));
  await user.type(screen.getByRole("textbox", { name: "Name" }), "Closed ones");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("button", { name: "Views: Closed ones" })).toBeVisible();
  expect(stored()).toHaveLength(2);
});

it("issues-views-row-menu: Rename puts a name field in place of the row, with the same name rules", async () => {
  seed(view("Needs triage"), view("Other"));
  const { user, openMenu } = await open();
  const menu = await openMenu();
  await user.click(menu.getByRole("button", { name: "More actions for Needs triage" }));
  await user.click(menu.getByRole("menuitem", { name: "Rename" }));
  const field = menu.getByRole("textbox", { name: "Name" });
  expect(field).toHaveValue("Needs triage");
  await user.clear(field);
  await user.type(field, "other");
  expect(menu.getByRole("alert")).toHaveTextContent("A view with this name already exists.");
  expect(menu.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.clear(field);
  await user.type(field, "NEEDS triage");
  await user.click(menu.getByRole("button", { name: "Save" }));
  expect(await menu.findByRole("button", { name: "NEEDS triage" })).toBeVisible();
  expect(stored().map((one) => (one as SavedView).name)).toEqual(["NEEDS triage", "Other"]);
});

it("issues-views-row-menu: Delete asks first, Cancel keeps the view, Delete removes only the saved view and leaves the filters", async () => {
  seed(view("Needs triage", { labels: ["bug"] }));
  const { user, openMenu } = await open();
  await user.click((await openMenu()).getByRole("button", { name: "Needs triage" }));
  const menu = await openMenu();
  await user.click(menu.getByRole("button", { name: "More actions for Needs triage" }));
  await user.click(menu.getByRole("menuitem", { name: "Delete" }));
  expect(menu.getByText("Delete “Needs triage”?")).toBeVisible();
  await user.click(menu.getByRole("button", { name: "Cancel" }));
  expect(stored()).toHaveLength(1);
  await user.click(menu.getByRole("button", { name: "More actions for Needs triage" }));
  await user.click(menu.getByRole("menuitem", { name: "Delete" }));
  await user.click(menu.getByRole("button", { name: "Delete" }));
  expect(await menu.findByText("No saved views yet.")).toBeVisible();
  expect(stored()).toEqual([]);
  expect(screen.getByRole("button", { name: "Views" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove label:bug" })).toBeVisible();
});

it("issues-views-failed: when the browser refuses to keep the view the form stays open as typed, says so, and adds nothing", async () => {
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  await user.click((await openMenu()).getByRole("button", { name: "Save current filters…" }));
  await user.type(screen.getByRole("textbox", { name: "Name" }), "Old bugs");
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new DOMException("full", "QuotaExceededError"); });
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Views can’t be saved in this browser. Nothing changed.");
  expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("Old bugs");
  expect(screen.getByRole("button", { name: "Views" })).toBeVisible();
  vi.restoreAllMocks();
  expect(stored()).toEqual([]);
});

it("issues-views-failed: an unreadable stored view is left out, the others work, and Forget it removes only that entry", async () => {
  seed(view("Good one"), { name: "Broken", state: "someday" }, "nonsense", view("good ONE"));
  const { user, openMenu } = await open();
  const menu = await openMenu();
  expect(menu.getByRole("button", { name: "Good one" })).toBeVisible();
  expect(menu.getAllByText("1 saved view couldn’t be read and was left out.")).toHaveLength(3);
  expect(menu.queryByRole("button", { name: "Broken" })).toBeNull();
  await user.click(menu.getAllByRole("button", { name: "Forget it" })[0]!);
  expect(menu.getAllByText("1 saved view couldn’t be read and was left out.")).toHaveLength(2);
  expect(stored()).toEqual([view("Good one"), "nonsense", view("good ONE")]);
  await user.click(menu.getByRole("button", { name: "Good one" }));
  expect(await screen.findByRole("button", { name: "Views: Good one" })).toBeVisible();
  expect(rows().length).toBeGreaterThan(0);
});

it("issues-views-failed: stored text that is not a list is one unreadable view, never overwritten by a save, and Forget it clears it", async () => {
  window.localStorage.setItem(VIEWS_KEY, "{oops");
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  const menu = await openMenu();
  expect(menu.getByText("1 saved view couldn’t be read and was left out.")).toBeVisible();
  await user.click(menu.getByRole("button", { name: "Save current filters…" }));
  await user.type(screen.getByRole("textbox", { name: "Name" }), "Old bugs");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Views can’t be saved in this browser. Nothing changed.");
  expect(window.localStorage.getItem(VIEWS_KEY)).toBe("{oops");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await user.click(screen.getByRole("button", { name: "Forget it" }));
  expect(window.localStorage.getItem(VIEWS_KEY)).toBeNull();
  expect(await screen.findByText("No saved views yet.")).toBeVisible();
});

it("issues-views-menu: on a phone the views sit at the top of the Filters sheet", async () => {
  seed(view("Everything"));
  setViewportWidth(390);
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(screen.queryByRole("button", { name: /^Views/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Filters" }));
  const sheet = await screen.findByRole("dialog", { name: "Filters" });
  expect(within(sheet).getByRole("button", { name: "Everything" })).toBeVisible();
  const first = sheet.querySelector(".iss-views");
  expect(first?.compareDocumentPosition(within(sheet).getByRole("group", { name: "Tracker" })) ?? 0).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
});

it("issues-views-row-menu: focuses first item, Escape closes only the row menu, and delete/cancel restore focus", async () => {
  seed(view("Needs triage"), view("Other"));
  const { user, openMenu } = await open();
  await user.click(screen.getByRole("button", { name: "Closed 2" }));
  const menu = await openMenu();

  // Opening the row menu focuses its first menuitem; Escape closes only the row menu and restores focus to More actions.
  const more = menu.getByRole("button", { name: "More actions for Needs triage" });
  await user.click(more);
  expect(menu.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(menu.queryByRole("menu", { name: "Needs triage actions" })).toBeNull();
  expect(screen.getByRole("dialog", { name: "Views" })).toBeVisible();
  expect(more).toHaveFocus();

  // Entering Delete confirmation moves focus into the confirmation; Cancel restores focus to More actions.
  await user.click(more);
  await user.click(menu.getByRole("menuitem", { name: "Delete" }));
  expect(menu.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.click(menu.getByRole("button", { name: "Cancel" }));
  expect(menu.getByRole("button", { name: "More actions for Needs triage" })).toHaveFocus();

  // Cancelling Rename restores focus to More actions.
  await user.click(menu.getByRole("button", { name: "More actions for Needs triage" }));
  await user.click(menu.getByRole("menuitem", { name: "Rename" }));
  await user.click(menu.getByRole("button", { name: "Cancel" }));
  expect(menu.getByRole("button", { name: "More actions for Needs triage" })).toHaveFocus();

  // Cancelling Save restores focus to Save current filters.
  await user.click(menu.getByRole("button", { name: "Save current filters…" }));
  await user.click(menu.getByRole("button", { name: "Cancel" }));
  expect(menu.getByRole("button", { name: "Save current filters…" })).toHaveFocus();

  // Second Escape (with no row menu open) closes the outer Views popover.
  await user.keyboard("{Escape}");
  await gone();
});

it("issues-views-failed: Forget it preserves readable views and reports failure when reading storage throws", async () => {
  seed(view("Good one"), { name: "Broken", state: "someday" });
  const { user, openMenu } = await open();
  const menu = await openMenu();
  expect(menu.getByRole("button", { name: "Good one" })).toBeVisible();
  expect(menu.getByText("1 saved view couldn’t be read and was left out.")).toBeVisible();

  const origGetItem = Storage.prototype.getItem;
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(function (this: Storage, key: string) {
    if (key === VIEWS_KEY) throw new Error("Temporary storage failure");
    return origGetItem.call(this, key);
  });
  const setSpy = vi.spyOn(Storage.prototype, "setItem");
  const removeSpy = vi.spyOn(Storage.prototype, "removeItem");

  await user.click(menu.getByRole("button", { name: "Forget it" }));

  expect(setSpy).not.toHaveBeenCalled();
  expect(removeSpy).not.toHaveBeenCalled();
  expect(await menu.findByRole("alert")).toHaveTextContent("Views can’t be saved in this browser. Nothing changed.");
  expect(menu.getByRole("button", { name: "Good one" })).toBeVisible();
  expect(menu.getByText("1 saved view couldn’t be read and was left out.")).toBeVisible();

  vi.restoreAllMocks();
  expect(stored()).toEqual([view("Good one"), { name: "Broken", state: "someday" }]);
});

it("issues-views-failed: Forget it preserves views and reports failure when setItem throws", async () => {
  seed(view("Good one"), { name: "Broken", state: "someday" });
  const { user, openMenu } = await open();
  const menu = await openMenu();

  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("full", "QuotaExceededError");
  });
  const removeSpy = vi.spyOn(Storage.prototype, "removeItem");

  await user.click(menu.getByRole("button", { name: "Forget it" }));

  expect(removeSpy).not.toHaveBeenCalled();
  expect(await menu.findByRole("alert")).toHaveTextContent("Views can’t be saved in this browser. Nothing changed.");
  expect(menu.getByRole("button", { name: "Good one" })).toBeVisible();
  expect(menu.getByText("1 saved view couldn’t be read and was left out.")).toBeVisible();

  vi.restoreAllMocks();
  expect(stored()).toEqual([view("Good one"), { name: "Broken", state: "someday" }]);
});

it("issues-views-failed: retrying Forget it after a transient read failure clears the alert and removes only the unreadable entry", async () => {
  seed(view("Good one"), { name: "Broken", state: "someday" });
  const { user, openMenu } = await open();
  const menu = await openMenu();

  const origGetItem = Storage.prototype.getItem;
  let failedOnce = false;
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(function (this: Storage, key: string) {
    if (key === VIEWS_KEY && !failedOnce) {
      failedOnce = true;
      throw new Error("Temporary storage failure");
    }
    return origGetItem.call(this, key);
  });
  const setSpy = vi.spyOn(Storage.prototype, "setItem");
  const removeSpy = vi.spyOn(Storage.prototype, "removeItem");

  await user.click(menu.getByRole("button", { name: "Forget it" }));
  expect(setSpy).not.toHaveBeenCalled();
  expect(removeSpy).not.toHaveBeenCalled();
  expect(await menu.findByRole("alert")).toHaveTextContent("Views can’t be saved in this browser. Nothing changed.");
  expect(menu.getByRole("button", { name: "Good one" })).toBeVisible();

  await user.click(menu.getByRole("button", { name: "Forget it" }));
  expect(menu.queryByRole("alert")).toBeNull();
  expect(menu.queryByText(/couldn’t be read/)).toBeNull();
  expect(menu.getByRole("button", { name: "Good one" })).toBeVisible();
  expect(removeSpy).not.toHaveBeenCalled();

  vi.restoreAllMocks();
  expect(stored()).toEqual([view("Good one")]);
});
