import type { IssueQuery, IssueSort } from "../contract";

/**
 * Saved views of the Issues list (issues-views-*). They live in this browser only: one flat list for the whole page, kept as one
 * JSON array under one key, never sent to the service. A view stores the state tab, labels, assignee, search text and sort, and
 * not the tracker. Everything read back is validated: an entry that is not a view is left out of the list and counted, and a
 * write never drops an entry it could not read.
 */
export interface SavedView {
  name: string;
  state: IssueQuery["state"];
  labels: string[];
  assignee: IssueQuery["assignee"];
  text: string;
  sort: IssueSort;
}

export const VIEWS_KEY = "orbyn.issues.views";
export const MAX_VIEWS = 20;
export const MAX_NAME = 40;
const MAX_LABELS = 50;
const MAX_TEXT = 1000;

/** An entry of the stored array that is not a readable view; `index` is its place in the array. */
export interface UnreadableView { index: number }
export interface ViewsRead { views: SavedView[]; unreadable: UnreadableView[] }

const isState = (value: unknown): value is SavedView["state"] => value === "open" || value === "closed" || value === "all";
const isAssignee = (value: unknown): value is SavedView["assignee"] => value === "any" || value === "me" || value === "none";
const isSort = (value: unknown): value is IssueSort => value === "updated" || value === "created";

/** One stored entry as a view, or null when its shape is not exactly a view. Nothing parsed is trusted. */
export function parseView(entry: unknown): SavedView | null {
  if (typeof entry !== "object" || entry === null || Array.isArray(entry)) return null;
  const one = entry as Record<string, unknown>;
  const { name, state, labels, assignee, text, sort } = one;
  if (typeof name !== "string" || name.trim() === "" || name !== name.trim() || name.length > MAX_NAME) return null;
  if (!isState(state) || !isAssignee(assignee) || !isSort(sort) || typeof text !== "string" || text.length > MAX_TEXT) return null;
  if (!Array.isArray(labels) || labels.length > MAX_LABELS || !labels.every((label) => typeof label === "string" && label !== "" && label.length <= MAX_TEXT)) return null;
  return { name, state, labels: [...new Set(labels as string[])], assignee, text, sort };
}

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** The stored array as it is, or null when nothing is stored. Throws when storage cannot be read or the text is not an array. */
function rawEntries(): unknown[] | null {
  const text = window.localStorage.getItem(VIEWS_KEY);
  if (text === null) return null;
  const parsed: unknown = JSON.parse(text);
  if (!Array.isArray(parsed)) throw new Error("not a list");
  return parsed;
}

/** The readable views in stored order and the entries left out (a second entry with a name already taken counts as unreadable). */
export function readViews(): ViewsRead {
  let raw: unknown[] | null;
  try { raw = rawEntries(); } catch {
    // Storage refused the read, or what is stored is not a list at all: the one thing stored there is unreadable, only when it exists.
    try { return { views: [], unreadable: window.localStorage.getItem(VIEWS_KEY) === null ? [] : [{ index: 0 }] }; } catch { return { views: [], unreadable: [] }; }
  }
  return classify(raw ?? []);
}

function classify(raw: unknown[]): ViewsRead {
  const views: SavedView[] = [];
  const unreadable: UnreadableView[] = [];
  raw.forEach((entry, index) => {
    const view = parseView(entry);
    if (view && !views.some((one) => same(one.name, view.name))) views.push(view);
    else unreadable.push({ index });
  });
  return { views, unreadable };
}

/** Applies one change to the stored array, entries it could not read kept as they are. False when the browser would not keep it. */
function mutate(change: (raw: unknown[]) => unknown[] | null): boolean {
  try {
    let raw: unknown[];
    try { raw = rawEntries() ?? []; } catch {
      // A stored value that is not a list is never overwritten by a save: only Forget it replaces it.
      return false;
    }
    const next = change(raw);
    if (next === null) return false;
    window.localStorage.setItem(VIEWS_KEY, JSON.stringify(next));
    return window.localStorage.getItem(VIEWS_KEY) === JSON.stringify(next);
  } catch { return false; }
}

const indexOfName = (raw: unknown[], name: string) => raw.findIndex((entry) => { const view = parseView(entry); return view !== null && same(view.name, name); });

/** The reason a name cannot be used for a view, in the words the frames draw, or null when it can. `own` is the view being renamed. */
export function nameProblem(raw: string, views: readonly SavedView[], own?: string): string | null {
  const name = raw.trim();
  if (name === "") return "The name cannot be empty.";
  if (name.length > MAX_NAME) return "The name is over 40 characters.";
  if (views.some((view) => same(view.name, name) && !(own !== undefined && same(view.name, own)))) return "A view with this name already exists.";
  return null;
}

export const limitProblem = (views: readonly SavedView[]): string | null => (views.length >= MAX_VIEWS ? `You have ${MAX_VIEWS} saved views. Delete one to save another.` : null);

/** What a query becomes as a view. */
export function viewOf(name: string, query: IssueQuery): SavedView {
  // A search longer than a view may hold is cut to the stored limits, so every saved view stays readable.
  const labels = [...new Set(query.labels)].filter((label) => label !== "").map((label) => label.slice(0, MAX_TEXT)).slice(0, MAX_LABELS);
  return { name: name.trim(), state: query.state, labels, assignee: query.assignee, text: query.text.trim().slice(0, MAX_TEXT), sort: query.sort ?? "updated" };
}

/** The query a view sets: the tracker stays what it is, and the default sort is the absence of one. */
export function queryOf(view: SavedView, tracker: IssueQuery["tracker"], sortOffered: boolean): IssueQuery {
  return { tracker, state: view.state, labels: [...view.labels], assignee: view.assignee, text: view.text, ...(sortOffered && view.sort === "created" ? { sort: "created" as const } : {}) };
}

/** Whether the current filters are what the view stores, compared as saved (cut and deduped), so a view matches the query it was saved from. The sort is compared only while the service offers it. */
export function matches(view: SavedView, query: IssueQuery, sortOffered: boolean): boolean {
  const now = viewOf(view.name, query);
  const labels = (list: string[]) => [...list].sort().join("\n");
  return now.state === view.state && now.assignee === view.assignee && now.text === view.text && labels(now.labels) === labels(view.labels) && (!sortOffered || now.sort === view.sort);
}

/** Something to save: not the Open tab, or search text, a label or an assignee, or a sort other than Updated. */
export const hasSomething = (query: IssueQuery): boolean => query.state !== "open" || query.text.trim() !== "" || query.labels.length > 0 || query.assignee !== "any" || (query.sort ?? "updated") !== "updated";

const STATE_WORDS = { open: "Open", closed: "Closed", all: "All" } as const;
/** "Open · label bug · assigned to me · sort Updated": what a view stores, never the tracker. */
export function summary(view: SavedView): string {
  return [
    STATE_WORDS[view.state],
    ...(view.labels.length > 0 ? [`${view.labels.length === 1 ? "label" : "labels"} ${view.labels.join(", ")}`] : []),
    ...(view.assignee === "me" ? ["assigned to me"] : view.assignee === "none" ? ["unassigned"] : []),
    ...(view.text ? [`“${view.text}”`] : []),
    `sort ${view.sort === "created" ? "Created" : "Updated"}`,
  ].join(" · ");
}

export function addView(view: SavedView): boolean {
  return mutate((raw) => (raw.filter((entry) => parseView(entry) !== null).length >= MAX_VIEWS || indexOfName(raw, view.name) >= 0 ? null : [...raw, view]));
}
export function updateView(view: SavedView): boolean {
  return mutate((raw) => { const at = indexOfName(raw, view.name); return at < 0 ? null : raw.map((entry, index) => (index === at ? { ...view, name: (parseView(entry) as SavedView).name } : entry)); });
}
export function renameView(from: string, to: string): boolean {
  return mutate((raw) => {
    const at = indexOfName(raw, from);
    const taken = indexOfName(raw, to);
    if (at < 0 || to.trim() === "" || (taken >= 0 && taken !== at)) return null;
    return raw.map((entry, index) => (index === at ? { ...(parseView(entry) as SavedView), name: to.trim() } : entry));
  });
}
export function deleteView(name: string): boolean {
  return mutate((raw) => { const at = indexOfName(raw, name); return at < 0 ? null : raw.filter((_, index) => index !== at); });
}
/** Removes one entry that cannot be read, by its place, and only while that entry still cannot be read. A value that is not a list goes whole. */
export function forgetView(index: number): boolean {
  try {
    let raw: unknown[] | null;
    try { raw = rawEntries(); } catch { window.localStorage.removeItem(VIEWS_KEY); return true; }
    if (raw === null || !classify(raw).unreadable.some((one) => one.index === index)) return true;
    window.localStorage.setItem(VIEWS_KEY, JSON.stringify(raw.filter((_, at) => at !== index)));
    return true;
  } catch { return false; }
}
