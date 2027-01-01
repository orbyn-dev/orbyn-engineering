import { afterEach, expect, it, vi } from "vitest";
import { addView, deleteView, forgetView, matches, nameProblem, parseView, readViews, renameView, summary, tryReadViews, updateView, viewOf, VIEWS_KEY, type SavedView } from "./views";
import type { IssueQuery } from "../contract";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  window.localStorage.removeItem(VIEWS_KEY);
});
const good: SavedView = { name: "A", state: "open", labels: ["bug"], assignee: "any", text: "", sort: "updated" };

it("issues-views-failed: parseView accepts exactly a view and nothing else, whatever was stored", () => {
  expect(parseView(good)).toEqual(good);
  for (const bad of [null, 4, "x", [], { ...good, name: "" }, { ...good, name: " A" }, { ...good, name: "x".repeat(41) }, { ...good, state: "no" }, { ...good, labels: "bug" }, { ...good, labels: [1] }, { ...good, assignee: "riley" }, { ...good, text: 5 }, { ...good, sort: "oldest" }]) {
    expect(parseView(bad)).toBeNull();
  }
});

it("issues-views-failed: a list that is not JSON, or not a list, reads as one unreadable entry and none when nothing is stored", () => {
  expect(readViews()).toEqual({ views: [], unreadable: [] });
  window.localStorage.setItem(VIEWS_KEY, "{");
  expect(readViews()).toEqual({ views: [], unreadable: [{ index: 0 }] });
  window.localStorage.setItem(VIEWS_KEY, JSON.stringify({ a: 1 }));
  expect(readViews().unreadable).toHaveLength(1);
  expect(addView(parseView(good)!)).toBe(false);
  expect(forgetView(0)).toBe(true);
  expect(window.localStorage.getItem(VIEWS_KEY)).toBeNull();
});

it("issues-views-save-refused: names are unique ignoring case, at most 40 characters, and a rename may change its own case", () => {
  const views = [parseView(good)!];
  expect(nameProblem("a", views)).toBe("A view with this name already exists.");
  expect(nameProblem("a", views, "A")).toBeNull();
  expect(nameProblem("   ", views)).toBe("The name cannot be empty.");
  expect(nameProblem("y".repeat(41), views)).toBe("The name is over 40 characters.");
  expect(nameProblem("y".repeat(40), views)).toBeNull();
});

it("issues-views-menu: the summary names the tab, labels, assignee, search and sort", () => {
  expect(summary({ ...good, state: "closed", labels: ["bug", "auth"], assignee: "none", text: "login", sort: "created" })).toBe("Closed · labels bug, auth · unassigned · “login” · sort Created");
});

it("issues-views-save: a search over the stored limits is cut so the saved view stays readable", () => {
  const long: IssueQuery = { tracker: null, state: "open", labels: Array.from({ length: 60 }, (_, i) => `l${i}`), assignee: "any", text: "x".repeat(1500), sort: "updated" };
  const view = viewOf("Big", long);
  expect(view.labels).toHaveLength(50);
  expect(view.text).toHaveLength(1000);
  expect(parseView(view)).not.toBeNull();
});

it("issues-views-save: a view cut or deduped on save still matches the query it was saved from, so it is not shown as edited", () => {
  const long: IssueQuery = { tracker: null, state: "open", labels: ["a", "a", "", ...Array.from({ length: 60 }, (_, i) => `l${i}`)], assignee: "any", text: `  ${"x".repeat(1500)}  `, sort: "updated" };
  const saved = viewOf("Big", long);
  expect(matches(saved, long, true)).toBe(true);
  expect(matches(saved, { ...long, state: "closed" }, true)).toBe(false);
  expect(matches(saved, { ...long, text: "short" }, true)).toBe(false);
});

function syntheticStorageFixture(values: unknown[] = [good, null]) {
  const storage = {
    getItem: vi.fn(() => JSON.stringify(values)),
    setItem: vi.fn(),
    removeItem: vi.fn(),
  };
  vi.stubGlobal("localStorage", storage);
  expect(readViews().unreadable).toEqual([{ index: 1 }]);
  return storage;
}

it("issues-views-failed: retains readable saved views if rereading the list fails during forgetView", () => {
  const store = syntheticStorageFixture();
  store.getItem.mockImplementationOnce(() => {
    throw new Error("Temporary storage failure");
  });
  const result = forgetView(1);
  expect(store.removeItem).not.toHaveBeenCalled();
  expect(store.setItem).not.toHaveBeenCalled();
  expect(result).toBe(false);
});

it("issues-views-failed: removes just the unreadable entry when the list remains readable", () => {
  const store = syntheticStorageFixture();
  expect(forgetView(1)).toBe(true);
  expect(store.setItem).toHaveBeenCalledWith(VIEWS_KEY, JSON.stringify([good]));
  expect(store.removeItem).not.toHaveBeenCalled();
});

it("issues-views-failed: tryReadViews distinguishes inaccessible storage from empty and malformed values", () => {
  expect(tryReadViews()).toEqual({ views: [], unreadable: [] });
  window.localStorage.setItem(VIEWS_KEY, "{bad");
  expect(tryReadViews()).toEqual({ views: [], unreadable: [{ index: 0 }] });
  window.localStorage.setItem(VIEWS_KEY, JSON.stringify({ not: "array" }));
  expect(tryReadViews()).toEqual({ views: [], unreadable: [{ index: 0 }] });
  window.localStorage.setItem(VIEWS_KEY, JSON.stringify([good]));
  expect(tryReadViews()).toEqual({ views: [good], unreadable: [] });

  vi.stubGlobal("localStorage", {
    getItem: vi.fn(() => {
      throw new Error("Storage blocked");
    }),
    setItem: vi.fn(),
    removeItem: vi.fn(),
  });
  expect(tryReadViews()).toBeNull();
  expect(readViews()).toEqual({ views: [], unreadable: [] });
});

it("issues-views-failed: malformed JSON or non-array values are removed only at index 0 and refuse writes", () => {
  for (const rawValue of ["{oops", "null", "123", JSON.stringify({ a: 1 })]) {
    const store = {
      getItem: vi.fn(() => rawValue),
      setItem: vi.fn(),
      removeItem: vi.fn(),
    };
    vi.stubGlobal("localStorage", store);
    expect(readViews()).toEqual({ views: [], unreadable: [{ index: 0 }] });
    expect(addView(good)).toBe(false);
    expect(updateView(good)).toBe(false);
    expect(renameView(good.name, "B")).toBe(false);
    expect(deleteView(good.name)).toBe(false);
    expect(store.setItem).not.toHaveBeenCalled();
    expect(store.removeItem).not.toHaveBeenCalled();

    // A stale non-zero index does not wipe a non-list value.
    expect(forgetView(1)).toBe(true);
    expect(store.removeItem).not.toHaveBeenCalled();

    expect(forgetView(0)).toBe(true);
    expect(store.removeItem).toHaveBeenCalledWith(VIEWS_KEY);
    expect(store.setItem).not.toHaveBeenCalled();
  }
});

it("issues-views-failed: write failures and read failures in mutations return false cleanly without wiping storage", () => {
  const store = syntheticStorageFixture();
  store.setItem.mockImplementationOnce(() => {
    throw new DOMException("full", "QuotaExceededError");
  });
  expect(forgetView(1)).toBe(false);
  expect(store.removeItem).not.toHaveBeenCalled();

  // An index that is now readable is not removed.
  expect(forgetView(0)).toBe(true);
  expect(store.setItem).toHaveBeenCalledTimes(1);
  expect(store.removeItem).not.toHaveBeenCalled();

  const malformedStore = {
    getItem: vi.fn(() => "{oops"),
    setItem: vi.fn(),
    removeItem: vi.fn(() => {
      throw new Error("Remove blocked");
    }),
  };
  vi.stubGlobal("localStorage", malformedStore);
  expect(forgetView(0)).toBe(false);

  const blockedStore = {
    getItem: vi.fn(() => {
      throw new Error("Read blocked");
    }),
    setItem: vi.fn(),
    removeItem: vi.fn(),
  };
  vi.stubGlobal("localStorage", blockedStore);
  expect(addView(good)).toBe(false);
  expect(updateView(good)).toBe(false);
  expect(renameView(good.name, "B")).toBe(false);
  expect(deleteView(good.name)).toBe(false);
  expect(blockedStore.setItem).not.toHaveBeenCalled();
  expect(blockedStore.removeItem).not.toHaveBeenCalled();
});
