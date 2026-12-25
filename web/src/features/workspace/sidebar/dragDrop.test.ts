import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { threadToken } from "../../../product/composer/skillMention";
import type { ThreadSections } from "./groups";
import { dropTargetAt, finishDrop, mentionInComposer, sameTarget, threadIdAt } from "./dragDrop";

const lifecycle = (patch: Partial<NonNullable<Thread["lifecycle"]>> = {}) => ({
  pinned_at: null,
  archived_at: null,
  settled_at: null,
  snoozed_until: null,
  unread: false,
  auto_settle: null,
  position: 0,
  parent_thread_id: null,
  relation: null,
  permission_mode: "supervised" as const,
  ...patch,
});

const thread = (id: string, patch: Partial<Thread> = {}): Thread => ({
  id,
  project_id: "p-app",
  title: `Thread ${id}`,
  engine: "claude",
  model: null,
  cwd: "/tmp/project",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: "completed",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  scratch: false,
  lifecycle: lifecycle(),
  ...patch,
});

const sections = (entries: Partial<Record<keyof ThreadSections, Thread[]>> = {}): ThreadSections => ({
  pinned: [],
  active: [],
  working: [],
  snoozed: [],
  settled: [],
  ...entries,
});

const box = (top: number, height = 20) =>
  ({ top, height, bottom: top + height, left: 0, right: 100, width: 100, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;

const inList = (list: HTMLElement, kind: "threadItem" | "dropSection", value: string, top: number, height = 20) => {
  const row = document.createElement("div");
  if (kind === "threadItem") row.dataset.threadItem = value;
  else row.dataset.dropSection = value;
  row.getBoundingClientRect = () => box(top, height);
  list.append(row);
  return row;
};

const row = (list: HTMLElement, id: string, section: string, top: number, height = 20) => {
  const element = inList(list, "threadItem", id, top, height);
  element.dataset.section = section;
  return element;
};

describe("dropTargetAt", () => {
  it("puts a drop above the first row at the top of the pinned section", () => {
    const list = document.createElement("div");
    row(list, "a", "active", 40);
    expect(dropTargetAt(list, 10, "c", sections())).toEqual({ section: "pinned", index: 0 });
  });

  it("uses a section marker under the pointer", () => {
    const list = document.createElement("div");
    inList(list, "dropSection", "active", 0);
    row(list, "a", "active", 30);
    expect(dropTargetAt(list, 10, "b", sections())).toEqual({ section: "active", index: 0 });
    inList(list, "dropSection", "none", 60);
    expect(dropTargetAt(list, 65, "b", sections())).toBeNull();
  });

  it("skips the row being dragged and places the drop before or after the row under it", () => {
    const list = document.createElement("div");
    const all = sections({ active: [thread("a"), thread("b"), thread("c")] });
    row(list, "a", "active", 0);
    row(list, "b", "active", 20);
    row(list, "c", "active", 40);
    // The pointer is in the top half of b once a (the dragged row) is skipped.
    expect(dropTargetAt(list, 25, "a", all)).toEqual({ section: "active", index: 0 });
    expect(dropTargetAt(list, 35, "a", all)).toEqual({ section: "active", index: 1 });
    // The last row's lower half is after it.
    expect(dropTargetAt(list, 55, "a", all)).toEqual({ section: "active", index: 2 });
  });

  it("does not drop into the working shelf or a snoozed section", () => {
    const list = document.createElement("div");
    row(list, "a", "working", 0);
    row(list, "b", "snoozed", 20);
    expect(dropTargetAt(list, 10, "c", sections())).toBeNull();
    expect(dropTargetAt(list, 30, "c", sections())).toBeNull();
  });

  it("answers the pinned top when every row under the pointer is the dragged one", () => {
    const list = document.createElement("div");
    row(list, "a", "active", 0);
    expect(dropTargetAt(list, 10, "a", sections())).toEqual({ section: "pinned", index: 0 });
  });
});

describe("threadIdAt", () => {
  it("names the row the pointer is over, and keeps the first row above the list", () => {
    const list = document.createElement("div");
    row(list, "a", "active", 0);
    row(list, "b", "active", 30);
    expect(threadIdAt(list, -5)).toBe("a");
    expect(threadIdAt(list, 10)).toBe("a");
    expect(threadIdAt(list, 35)).toBe("b");
    expect(threadIdAt(list, 500)).toBe("b");
  });
});

describe("sameTarget", () => {
  it("compares the destination a drag is over", () => {
    expect(sameTarget({ section: "active", index: 1 }, { section: "active", index: 1 })).toBe(true);
    expect(sameTarget({ section: "active", index: 1 }, { section: "active", index: 2 })).toBe(false);
    expect(sameTarget({ section: "pinned", index: 0 }, { section: "active", index: 0 })).toBe(false);
    expect(sameTarget(null, null)).toBe(true);
    expect(sameTarget(null, { section: "pinned", index: 0 })).toBe(false);
  });
});

let mock: MockApi;
const orders: string[][] = [];

const sent = () =>
  vi.mocked(fetch).mock.calls.map(([input, init]) => ({
    method: init?.method ?? "GET",
    url: String(input),
    body: typeof init?.body === "string" ? JSON.parse(init.body) as unknown : undefined,
  }));

/** The service's own record, so a PATCH finds the thread this sidebar is moving. */
const seed = (...threads: Thread[]) => mock.threads.push(...threads);

beforeEach(() => {
  mock = installMockFetch();
  orders.length = 0;
  useWorkspace.setState({ threads: {}, threadIds: {}, projects: { data: [], error: null, loading: false } });
  useUi.setState({ drafts: {} });
  const real = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (String(input) === "/api/threads/order") {
      orders.push((JSON.parse(String(init?.body)) as { ids: string[] }).ids);
      return new Response(null, { status: 204 });
    }
    return real(input, init);
  }));
});

const context = (current: ThreadSections, pushToast = vi.fn()) => ({
  sectionsRef: { current },
  putThread: useWorkspace.getState().putThread,
  pushToast,
});

describe("finishDrop", () => {
  it("reorders a section when the drop changes the order, and sends the order to the service", async () => {
    const a = thread("a", { lifecycle: lifecycle({ position: 1 }) });
    const b = thread("b", { lifecycle: lifecycle({ position: 2 }) });
    const c = thread("c", { lifecycle: lifecycle({ position: 3 }) });
    useWorkspace.setState({ threads: { a, b, c } });
    await finishDrop(c, "active", { section: "active", index: 0 }, context(sections({ active: [a, b, c] })));

    expect(orders).toEqual([["c", "a", "b"]]);
    expect(useWorkspace.getState().threads.c?.lifecycle?.position).toBe(-3);
    expect(useWorkspace.getState().threads.a?.lifecycle?.position).toBe(-2);
    expect(useWorkspace.getState().threads.b?.lifecycle?.position).toBe(-1);
  });

  it("does not send an order when the drop leaves the section exactly as it was", async () => {
    const a = thread("a");
    const b = thread("b");
    useWorkspace.setState({ threads: { a, b } });
    await finishDrop(b, "active", { section: "active", index: 1 }, context(sections({ active: [a, b] })));
    expect(orders).toEqual([]);
    expect(sent().filter((request) => request.method === "PATCH")).toEqual([]);
  });

  it("pins a thread dropped at the top of the pinned section, then saves the section order", async () => {
    const a = thread("a");
    seed(a);
    useWorkspace.setState({ threads: { a } });
    await finishDrop(a, "active", { section: "pinned", index: 0 }, context(sections({ active: [a] })));

    const patch = sent().find((request) => request.method === "PATCH");
    expect(patch?.url).toBe("/api/threads/a");
    expect(patch?.body).toEqual({ pinned: true });
    expect(useWorkspace.getState().threads.a?.lifecycle?.pinned_at).not.toBeNull();
    expect(orders).toEqual([["a"]]);
  });

  it("unpins a thread moved from pinned to active before saving the active order", async () => {
    const a = thread("a", { lifecycle: lifecycle({ pinned_at: "2026-01-01T00:00:00Z" }) });
    const b = thread("b");
    seed(a, b);
    useWorkspace.setState({ threads: { a, b } });
    await finishDrop(a, "pinned", { section: "active", index: 0 }, context(sections({ pinned: [a], active: [b] })));

    expect(sent().find((request) => request.method === "PATCH")?.body).toEqual({ pinned: false });
    expect(orders).toEqual([["a", "b"]]);
    expect(useWorkspace.getState().threads.a?.lifecycle?.pinned_at).toBeNull();
  });

  it("wakes a snoozed thread and pins it when dropped on the pinned section", async () => {
    const a = thread("a", { lifecycle: lifecycle({ snoozed_until: "2026-01-02T00:00:00Z" }) });
    seed(a);
    useWorkspace.setState({ threads: { a } });
    await finishDrop(a, "snoozed", { section: "pinned", index: 0 }, context(sections({ snoozed: [a] })));

    expect(sent().find((request) => request.method === "PATCH")?.body).toEqual({ wake: true, pinned: true });
    expect(orders).toEqual([["a"]]);
  });

  it("settles a thread dropped on the settled shelf, and a settled thread stays put without another write", async () => {
    const a = thread("a");
    const settled = thread("s", { lifecycle: lifecycle({ settled_at: "2026-01-01T00:00:00Z" }) });
    seed(a, settled);
    useWorkspace.setState({ threads: { a, s: settled } });
    await finishDrop(a, "active", { section: "settled", index: 0 }, context(sections({ active: [a] })));
    expect(sent().find((request) => request.method === "PATCH")?.body).toEqual({ settled: true });
    expect(orders).toEqual([]);

    const before = sent().length;
    await finishDrop(settled, "settled", { section: "settled", index: 0 }, context(sections({ settled: [settled] })));
    expect(sent()).toHaveLength(before);
  });

  it("un-settles a thread dropped from the settled shelf back into active", async () => {
    const settled = thread("s", { lifecycle: lifecycle({ settled_at: "2026-01-01T00:00:00Z" }) });
    seed(settled);
    useWorkspace.setState({ threads: { s: settled } });
    await finishDrop(settled, "settled", { section: "active", index: 0 }, context(sections({ settled: [settled] })));

    expect(sent().find((request) => request.method === "PATCH")?.body).toEqual({ settled: false });
    expect(orders).toEqual([["s"]]);
    expect(useWorkspace.getState().threads.s?.lifecycle?.settled_at).toBeNull();
  });

  it("says in a toast why a move was refused, and does not save an order for it", async () => {
    const a = thread("a");
    seed(a);
    useWorkspace.setState({ threads: { a } });
    mock.fail("/api/threads/a", 1, 500, "internal", "The move failed.");
    const pushToast = vi.fn();
    await finishDrop(a, "active", { section: "pinned", index: 0 }, context(sections({ active: [a] }), pushToast));

    expect(pushToast).toHaveBeenCalledWith("Couldn't move the thread. The move failed.");
    expect(orders).toEqual([]);
  });

  it("does not reorder active threads when unpinning is declined or fails", async () => {
    const pinned = thread("p", { lifecycle: lifecycle({ pinned_at: "2026-01-01T00:00:00Z" }) });
    const active = thread("a");
    seed(pinned, active);
    useWorkspace.setState({ threads: { p: pinned, a: active } });

    useUi.setState({ confirmUnpin: true });
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    try {
      await finishDrop(pinned, "pinned", { section: "active", index: 0 }, context(sections({ pinned: [pinned], active: [active] })));
      expect(orders).toEqual([]);
    } finally {
      confirmSpy.mockRestore();
      useUi.setState({ confirmUnpin: false });
    }

    mock.fail("/api/threads/p", 1, 500, "internal", "Unpin failed.");
    await finishDrop(pinned, "pinned", { section: "active", index: 0 }, context(sections({ pinned: [pinned], active: [active] })));
    expect(orders).toEqual([]);
  });
});

describe("mentionInComposer", () => {
  it("adds a thread link to the selected thread's draft", () => {
    const a = thread("a", { title: "Fix the redirect" });
    mentionInComposer([a], "a");
    expect(useUi.getState().drafts.a).toBe(`${threadToken("a", "Fix the redirect")} `);
  });

  it("links every selected row and keeps the existing draft, trimming its end", () => {
    const a = thread("a", { title: "One" });
    const b = thread("b", { title: "Two" });
    useUi.setState({ drafts: { a: "Compare   " } });
    mentionInComposer([a, b], "a");
    expect(useUi.getState().drafts.a).toBe(
      `Compare ${threadToken("a", "One")} ${threadToken("b", "Two")} `,
    );
  });

  it("uses the new-thread draft when no thread is open", () => {
    const a = thread("a", { title: "One" });
    mentionInComposer([a], null);
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe(`${threadToken("a", "One")} `);
  });
});
