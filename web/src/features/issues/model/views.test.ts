import { afterEach, expect, it } from "vitest";
import { addView, forgetView, matches, nameProblem, parseView, readViews, summary, viewOf, VIEWS_KEY, type SavedView } from "./views";
import type { IssueQuery } from "../contract";

afterEach(() => window.localStorage.removeItem(VIEWS_KEY));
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
