import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { Thread } from "../../../api/types";
import type { RowActions } from "./ThreadRow";
import { handleTreeKey, type TreeKeyContext } from "./treeKeys";

const thread = (id: string): Thread => ({
  id,
  project_id: "p1",
  title: `Thread ${id}`,
  engine: "codex",
  model: null,
  cwd: "/code",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  scratch: false,
});

const threads = { t1: thread("t1"), t2: thread("t2"), t3: thread("t3") };

function row(id: string): HTMLAnchorElement {
  const link = document.createElement("a");
  link.className = "thread-row";
  link.href = `#/threads/${id}`;
  link.dataset.threadItem = id;
  link.tabIndex = 0;
  link.textContent = id;
  return link;
}

function groupHead(expanded = true): HTMLButtonElement {
  const head = document.createElement("button");
  head.type = "button";
  head.className = "group-head";
  head.dataset.threadItem = "folder";
  head.setAttribute("aria-expanded", String(expanded));
  head.textContent = "Active";
  return head;
}

interface Tree {
  root: HTMLDivElement;
  t1: HTMLAnchorElement;
  head: HTMLButtonElement;
  t2: HTMLAnchorElement;
  t3: HTMLAnchorElement;
}

function tree(): Tree {
  const root = document.createElement("div");
  const t1 = row("t1");
  const head = groupHead();
  const t2 = row("t2");
  const t3 = row("t3");
  root.append(t1, head, t2, t3);
  document.body.append(root);
  return { root, t1, head, t2, t3 };
}

let setRenaming: Mock<(id: string) => void>;
let onMenu: Mock;
let context: TreeKeyContext;

beforeEach(() => {
  setRenaming = vi.fn<(id: string) => void>();
  onMenu = vi.fn();
  const actions = { onMenu } as unknown as RowActions;
  context = { tree: { current: null }, threads, setRenaming, actions };
});

afterEach(() => {
  document.body.replaceChildren();
});

function press(target: EventTarget, key: string, shiftKey = false, current = context) {
  const preventDefault = vi.fn();
  handleTreeKey({ target, key, shiftKey, preventDefault } as unknown as ReactKeyboardEvent, current);
  return preventDefault;
}

describe("handleTreeKey", () => {
  it("moves focus through the rows with the arrows and clamps at both ends", () => {
    const { root, t1, head, t2, t3 } = tree();
    context.tree.current = root;
    t1.focus();

    expect(press(t1, "ArrowDown")).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(head);
    press(head, "ArrowDown");
    expect(document.activeElement).toBe(t2);
    press(t2, "ArrowDown");
    expect(document.activeElement).toBe(t3);
    press(t3, "ArrowDown");
    expect(document.activeElement).toBe(t3);
    press(t3, "ArrowUp");
    expect(document.activeElement).toBe(t2);
    press(t1, "ArrowUp");
    expect(document.activeElement).toBe(t1);
  });

  it("leaves other targets and a missing tree alone", () => {
    const { root, t1 } = tree();
    context.tree.current = root;
    const outside = document.createElement("span");
    root.append(outside);
    t1.focus();
    expect(press(outside, "ArrowDown")).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(t1);

    const input = document.createElement("input");
    root.append(input);
    input.focus();
    expect(press(input, "ArrowDown")).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(input);

    const missing = { ...context, tree: { current: null } };
    expect(press(t1, "ArrowUp", false, missing)).not.toHaveBeenCalled();
  });

  it("collapses and expands a group with the left and right arrows", () => {
    const { root, head } = tree();
    context.tree.current = root;
    const click = vi.fn();
    head.addEventListener("click", click);

    expect(press(head, "ArrowLeft")).toHaveBeenCalledTimes(1);
    expect(click).toHaveBeenCalledTimes(1);
    expect(press(head, "ArrowRight")).toHaveBeenCalledTimes(1);
    expect(click).toHaveBeenCalledTimes(1);
    head.setAttribute("aria-expanded", "false");
    expect(press(head, "ArrowRight")).toHaveBeenCalledTimes(1);
    expect(click).toHaveBeenCalledTimes(2);
    expect(press(head, "ArrowLeft")).toHaveBeenCalledTimes(1);
    expect(click).toHaveBeenCalledTimes(2);
  });

  it("does not answer the group arrows on a thread row", () => {
    const { root, t1 } = tree();
    context.tree.current = root;
    expect(press(t1, "ArrowRight")).not.toHaveBeenCalled();
    expect(press(t1, "ArrowLeft")).not.toHaveBeenCalled();
  });

  it("renames a thread with F2, including from a child of its row", () => {
    const { root, t1, head } = tree();
    context.tree.current = root;
    const title = document.createElement("span");
    t1.append(title);

    expect(press(title, "F2")).toHaveBeenCalledTimes(1);
    expect(setRenaming).toHaveBeenCalledWith("t1");
    expect(press(head, "F2")).not.toHaveBeenCalled();
    expect(setRenaming).toHaveBeenCalledTimes(1);
    expect(press(t1, "Enter")).not.toHaveBeenCalled();
  });

  it("opens the row menu from the menu key or Shift+F10, at the row", () => {
    const { root, t1 } = tree();
    context.tree.current = root;
    t1.getBoundingClientRect = () =>
      ({ left: 10, right: 60, top: 20, bottom: 42, width: 50, height: 22, x: 10, y: 20, toJSON: () => ({}) }) as DOMRect;

    expect(press(t1, "ContextMenu")).toHaveBeenCalledTimes(1);
    expect(onMenu).toHaveBeenCalledWith({ clientX: 22, clientY: 42 }, threads.t1);
    onMenu.mockClear();

    expect(press(t1, "F10", true)).toHaveBeenCalledTimes(1);
    expect(onMenu).toHaveBeenCalledWith({ clientX: 22, clientY: 42 }, threads.t1);
    onMenu.mockClear();

    expect(press(t1, "F10", false)).not.toHaveBeenCalled();
    expect(onMenu).not.toHaveBeenCalled();
  });

  it("ignores a row that names no known thread", () => {
    const { root } = tree();
    const ghost = row("ghost");
    root.append(ghost);
    context.tree.current = root;

    expect(press(ghost, "F2")).not.toHaveBeenCalled();
    expect(setRenaming).not.toHaveBeenCalled();
    expect(press(ghost, "ContextMenu")).not.toHaveBeenCalled();
    expect(onMenu).not.toHaveBeenCalled();
  });
});
