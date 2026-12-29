import { act, fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Menu } from "./Menu";
import { Presence } from "./Presence";
import { captureFocusReturn, tabbables } from "./focusReturn";
import { usePopover } from "./usePopover";

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

const items = [{ label: "Rename" }, { label: "Delete" }];

it("skips a trigger hidden by its wrapper when restoring focus or tabbing past it", () => {
  const { container } = render(
    <main>
      <button type="button">before</button>
      <div><button type="button">trigger</button></div>
      <button type="button">after</button>
    </main>,
  );
  const before = screen.getByRole("button", { name: "before" });
  const trigger = screen.getByRole("button", { name: "trigger" });
  const after = screen.getByRole("button", { name: "after" });
  const saved = captureFocusReturn(trigger);
  trigger.parentElement!.style.display = "none";
  expect(tabbables(container)).toEqual([before, after]);
  saved.restore();
  expect(screen.getByRole("main")).toHaveFocus();
  captureFocusReturn(before).afterTrigger();
  expect(after).toHaveFocus();
  captureFocusReturn(after).beforeTrigger();
  expect(before).toHaveFocus();
});

it("skips disabled fieldset controls but keeps the first legend's control tabbable", () => {
  const { container } = render(
    <fieldset disabled>
      <legend><button type="button">enable</button></legend>
      <input aria-label="unavailable" />
      <a href="#help">help</a>
    </fieldset>,
  );
  const enable = screen.getByRole("button", { name: "enable" });
  const help = screen.getByRole("link", { name: "help" });
  expect(tabbables(container)).toEqual([enable, help]);
  captureFocusReturn(enable).afterTrigger();
  expect(help).toHaveFocus();
});

/** A list of rows; each has a trigger button and opens a menu from it or from a right-click. */
function Rows({ rows = ["a", "b", "c"] }: { rows?: string[] }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  return (
    <main>
      <ul>
        {rows.map((row) => (
          <li key={row} tabIndex={0} aria-label={`row ${row}`} onContextMenu={(event) => { event.preventDefault(); setMenu({ x: 5, y: 5 }); }}>
            <span>text {row}</span>
            <button type="button" onClick={() => setMenu({ x: 5, y: 5 })}>
              more {row}
            </button>
          </li>
        ))}
      </ul>
      <button type="button">after</button>
      <p id="plain" onContextMenu={(event) => { event.preventDefault(); setMenu({ x: 5, y: 5 }); }}>
        not focusable
      </p>
      <Presence>{menu ? <Menu {...menu} label="Actions" items={items} onClose={() => setMenu(null)} /> : null}</Presence>
    </main>
  );
}

const open = (name: string) => {
  const trigger = screen.getByRole("button", { name });
  trigger.focus();
  fireEvent.click(trigger);
  return trigger;
};

it("dismisses a menu at stale coordinates on resize and returns focus before fading", () => {
  render(<Rows />);
  const trigger = open("more b");
  fireEvent(window, new Event("resize"));
  expect(trigger).toHaveFocus();
  expect(screen.getByRole("menu", { hidden: true })).toHaveAttribute("inert");
});

it("returns to the trigger button when Escape closes the menu, before the exit fade ends", () => {
  render(<Rows />);
  const trigger = open("more b");
  expect(screen.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  expect(trigger).toHaveFocus();
  expect(screen.getByRole("menu", { hidden: true })).toHaveAttribute("inert");
});

it("returns a context menu to the row that was right-clicked", () => {
  render(<Rows />);
  const row = screen.getByRole("listitem", { name: "row b" });
  row.focus();
  fireEvent.contextMenu(screen.getByText("text b"));
  expect(screen.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
  fireEvent.click(screen.getByRole("menuitem", { name: "Rename" }));
  expect(row).toHaveFocus();
});

it("falls back to the neighbour, then the list, then the main region when the saved element is gone", () => {
  const { rerender } = render(<Rows />);
  open("more b");
  rerender(<Rows rows={["a", "c"]} />);
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  expect(document.activeElement).not.toBe(document.body);
  expect(screen.getByRole("listitem", { name: "row c" }).contains(document.activeElement) || screen.getByRole("listitem", { name: "row a" }).contains(document.activeElement)).toBe(true);
});

it("falls back to the list, then the main region, when no neighbour is left", () => {
  const { rerender, unmount } = render(<Rows rows={["a"]} />);
  open("more a");
  rerender(<Rows rows={[]} />);
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  expect(document.activeElement).toBe(document.querySelector("ul"));
  unmount();

  render(<Rows />);
  (document.activeElement as HTMLElement | null)?.blur();
  fireEvent.contextMenu(document.getElementById("plain")!);
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  expect(document.activeElement).toBe(document.querySelector("main"));
});

it("leaves focus on a focusable target that is clicked outside, and uses the saved element for one that is not", () => {
  render(<Rows />);
  open("more a");
  const after = screen.getByRole("button", { name: "after" });
  fireEvent.pointerDown(after);
  after.focus();
  act(() => void vi.advanceTimersByTime(500));
  expect(after).toHaveFocus();

  const trigger = open("more c");
  fireEvent.pointerDown(document.getElementById("plain")!);
  act(() => void vi.advanceTimersByTime(1));
  expect(trigger).toHaveFocus();
});

it("moves focus to the next element after the trigger on Tab, and to the one before it on Shift+Tab", () => {
  render(<Rows />);
  open("more c");
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Tab" });
  expect(screen.getByRole("button", { name: "after" })).toHaveFocus();
  act(() => void vi.advanceTimersByTime(500));

  open("more c");
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Tab", shiftKey: true });
  // The row is a tab stop before its own button.
  expect(screen.getByRole("listitem", { name: "row c" })).toHaveFocus();
  expect(screen.getByRole("menu", { hidden: true })).toHaveAttribute("inert");
});

it("does not close on a window blur, and does not close when focus is moved by code", () => {
  render(<Rows />);
  open("more a");
  const item = screen.getByRole("menuitem", { name: "Rename" });
  fireEvent(window, new Event("blur"));
  act(() => screen.getByRole("button", { name: "after" }).focus());
  act(() => void vi.advanceTimersByTime(500));
  expect(screen.getByRole("menu")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "after" })).toHaveFocus();
  expect(item).toBeInTheDocument();
});

it("closes on a key pressed outside, and on a route change, and leaves focus alone", () => {
  render(<Rows />);
  open("more a");
  const after = screen.getByRole("button", { name: "after" });
  act(() => after.focus());
  fireEvent.keyDown(after, { key: "a" });
  expect(after).toHaveFocus();
  act(() => void vi.advanceTimersByTime(500));
  expect(screen.queryByRole("menu")).toBeNull();

  open("more b");
  const item = screen.getByRole("menuitem", { name: "Rename" });
  fireEvent(window, new HashChangeEvent("hashchange"));
  act(() => void vi.advanceTimersByTime(500));
  expect(screen.queryByRole("menu")).toBeNull();
  expect(item.isConnected).toBe(false);
});

const chainItems = [
  { label: "Rename" },
  { label: "Move to…", children: [{ label: "Inbox", onSelect: () => moved() }, { label: "Later" }] },
];
const moved = vi.fn();

function Chain() {
  const [menu, setMenu] = useState(false);
  return (
    <main>
      <button type="button" onClick={() => setMenu(true)}>
        more
      </button>
      <Presence>{menu ? <Menu x={5} y={5} label="Actions" items={chainItems} onClose={() => setMenu(false)} /> : null}</Presence>
    </main>
  );
}

const openChild = () => {
  const trigger = screen.getByRole("button", { name: "more" });
  trigger.focus();
  fireEvent.click(trigger);
  const parent = screen.getByRole("menuitem", { name: "Move to…" });
  fireEvent.click(parent);
  return { trigger, parent };
};

it("closes only the child on Escape or ArrowLeft, and focuses the item that opened it", () => {
  render(<Chain />);
  const { parent } = openChild();
  fireEvent.keyDown(screen.getByRole("menu", { name: "Move to…" }), { key: "Escape" });
  expect(screen.queryByRole("menu", { name: "Move to…" })).toBeNull();
  expect(screen.getByRole("menu", { name: "Actions" })).toBeInTheDocument();
  expect(parent).toHaveFocus();

  fireEvent.click(parent);
  fireEvent.keyDown(screen.getByRole("menu", { name: "Move to…" }), { key: "ArrowLeft" });
  expect(screen.queryByRole("menu", { name: "Move to…" })).toBeNull();
  expect(parent).toHaveFocus();
});

it("closes the whole chain when the child chooses, and focus goes to the root trigger", () => {
  moved.mockClear();
  render(<Chain />);
  const { trigger } = openChild();
  fireEvent.click(screen.getByRole("menuitem", { name: "Inbox" }));
  expect(moved).toHaveBeenCalledTimes(1);
  expect(trigger).toHaveFocus();
  act(() => void vi.advanceTimersByTime(500));
  expect(screen.queryByRole("menu")).toBeNull();
});

/** A non-modal popover with two fields, between two other buttons. */
function Fields({ kind = "fields" as "fields" | "readonly" }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  usePopover({ kind, root, active: open, trigger: () => trigger.current, onClose: () => setOpen(false) });
  return (
    <main>
      <button type="button">before</button>
      <button ref={trigger} type="button" onClick={() => setOpen(!open)}>
        trigger
      </button>
      {open ? (
        <div ref={root} role="dialog" aria-label="Fields">
          <input aria-label="first" autoFocus />
          <input aria-label="last" />
        </div>
      ) : null}
      <button type="button">after</button>
    </main>
  );
}

it("walks its fields on Tab, closes after the last to the element after the trigger, with no wrap", () => {
  render(<Fields />);
  fireEvent.click(screen.getByRole("button", { name: "trigger" }));
  const first = screen.getByLabelText("first");
  const last = screen.getByLabelText("last");
  first.focus();
  expect(fireEvent.keyDown(first, { key: "Tab" })).toBe(true);
  last.focus();
  fireEvent.keyDown(last, { key: "Tab" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("button", { name: "after" })).toHaveFocus();
});

it("goes from the first field to the trigger on Shift+Tab with the popover open, then closes before it", () => {
  render(<Fields />);
  const trigger = screen.getByRole("button", { name: "trigger" });
  fireEvent.click(trigger);
  const first = screen.getByLabelText("first");
  first.focus();
  fireEvent.keyDown(first, { key: "Tab", shiftKey: true });
  expect(trigger).toHaveFocus();
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  fireEvent.keyDown(trigger, { key: "Tab", shiftKey: true });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("button", { name: "before" })).toHaveFocus();
});

it("enters the popover on Tab from the trigger, and Escape closes it back to the trigger", () => {
  render(<Fields />);
  const trigger = screen.getByRole("button", { name: "trigger" });
  fireEvent.click(trigger);
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Tab" });
  expect(screen.getByLabelText("first")).toHaveFocus();
  fireEvent.keyDown(screen.getByLabelText("last"), { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(trigger).toHaveFocus();
});

it("closes a read-only popover on Tab and moves on", () => {
  render(<Fields kind="readonly" />);
  fireEvent.click(screen.getByRole("button", { name: "trigger" }));
  fireEvent.keyDown(screen.getByLabelText("first"), { key: "Tab" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("button", { name: "after" })).toHaveFocus();
});

it("dismisses a popover on a window resize and returns focus to its trigger", () => {
  render(<Fields />);
  const trigger = screen.getByRole("button", { name: "trigger" });
  fireEvent.click(trigger);
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  fireEvent(window, new Event("resize"));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(trigger).toHaveFocus();
});

it("cancels a pending afterOutsideClick timer so it cannot steal focus after unmount", () => {
  render(
    <main>
      <button type="button">trigger</button>
      <p id="plain-cancel">plain</p>
    </main>,
  );
  const trigger = screen.getByRole("button", { name: "trigger" });
  const focusReturn = captureFocusReturn(trigger);
  const cancel = focusReturn.afterOutsideClick(document.getElementById("plain-cancel"));
  cancel();
  act(() => void vi.advanceTimersByTime(10));
  expect(trigger).not.toHaveFocus();
});

it("cancels submenu hoverTimer on pointer leave and renders shortcut hints as kbd", () => {
  render(
    <main>
      <Menu
        x={5}
        y={5}
        label="Actions"
        items={[
          { label: "Rename", shortcut: "⌘R" },
          { label: "Move to…", children: [{ label: "Inbox" }] },
        ]}
        onClose={() => undefined}
      />
    </main>,
  );
  const kbd = document.querySelector("kbd.menu-shortcut");
  expect(kbd).not.toBeNull();
  expect(kbd).toHaveTextContent("⌘R");

  const menu = screen.getByRole("menu", { name: "Actions" });
  fireEvent.pointerEnter(screen.getByRole("menuitem", { name: "Move to…" }));
  fireEvent.pointerLeave(menu);
  act(() => void vi.advanceTimersByTime(200));
  expect(screen.queryByRole("menu", { name: "Move to…" })).toBeNull();
});

it("shares a single global keydown, pointerdown, and hashchange listener across simultaneous overlays and removes them when all close", () => {
  const addDoc = vi.spyOn(document, "addEventListener");
  const removeDoc = vi.spyOn(document, "removeEventListener");
  const addWin = vi.spyOn(window, "addEventListener");
  const removeWin = vi.spyOn(window, "removeEventListener");

  function MultiOverlay({ openA, openB, openMenu }: { openA: boolean; openB: boolean; openMenu: boolean }) {
    const rootA = useRef<HTMLDivElement>(null);
    const rootB = useRef<HTMLDivElement>(null);
    usePopover({ kind: "fields", root: rootA, active: openA, onClose: () => undefined });
    usePopover({ kind: "readonly", root: rootB, active: openB, onClose: () => undefined });
    return (
      <main>
        {openA ? <div ref={rootA} role="dialog" aria-label="A"><button type="button">in A</button></div> : null}
        {openB ? <div ref={rootB} role="dialog" aria-label="B"><button type="button">in B</button></div> : null}
        {openMenu ? <Menu x={5} y={5} label="Actions" items={items} onClose={() => undefined} /> : null}
      </main>
    );
  }

  try {
    const view = render(<MultiOverlay openA openB openMenu />);
    const count = (spy: typeof addDoc, type: string, capture?: boolean) =>
      spy.mock.calls.filter(([event, , opts]) => event === type && (capture === undefined || opts === capture)).length;

    expect(count(addDoc, "keydown", true)).toBe(1);
    expect(count(addDoc, "pointerdown", true)).toBe(1);
    expect(count(addWin, "hashchange")).toBe(1);
    expect(count(removeDoc, "keydown", true)).toBe(0);
    expect(count(removeDoc, "pointerdown", true)).toBe(0);
    expect(count(removeWin, "hashchange")).toBe(0);

    // Closing two of three overlays keeps the shared listeners active.
    view.rerender(<MultiOverlay openA openB={false} openMenu={false} />);
    expect(count(removeDoc, "keydown", true)).toBe(0);
    expect(count(removeDoc, "pointerdown", true)).toBe(0);
    expect(count(removeWin, "hashchange")).toBe(0);

    // Closing the last overlay removes all shared global listeners.
    view.rerender(<MultiOverlay openA={false} openB={false} openMenu={false} />);
    expect(count(removeDoc, "keydown", true)).toBe(1);
    expect(count(removeDoc, "pointerdown", true)).toBe(1);
    expect(count(removeWin, "hashchange")).toBe(1);
    view.unmount();
  } finally {
    addDoc.mockRestore();
    removeDoc.mockRestore();
    addWin.mockRestore();
    removeWin.mockRestore();
  }
});

it("stores focusReturn targets in WeakRef and falls back cleanly when targets are collected", () => {
  const OriginalWeakRef = globalThis.WeakRef;
  const collected = new Set<WeakKey>();
  const tracked: WeakKey[] = [];

  class FakeWeakRef<T extends WeakKey> {
    private readonly value: T;
    constructor(value: T) {
      this.value = value;
      tracked.push(value);
    }
    deref(): T | undefined {
      return collected.has(this.value) ? undefined : this.value;
    }
  }

  globalThis.WeakRef = FakeWeakRef as unknown as WeakRefConstructor;
  try {
    render(
      <main>
        <ul>
          <li tabIndex={0} aria-label="row a"><button type="button">a</button></li>
          <li tabIndex={0} aria-label="row b"><button type="button">b</button></li>
          <li tabIndex={0} aria-label="row c"><button type="button">c</button></li>
        </ul>
      </main>,
    );
    const buttonB = screen.getByRole("button", { name: "b" });
    const rowA = screen.getByRole("listitem", { name: "row a" });
    const rowC = screen.getByRole("listitem", { name: "row c" });
    const list = document.querySelector("ul")!;
    const main = document.querySelector("main")!;

    const focusReturn = captureFocusReturn(buttonB);
    expect(tracked).toEqual([buttonB, rowC, rowA, list]);

    // When origin and neighbours are collected, restore falls back to the list.
    collected.add(buttonB);
    collected.add(rowC);
    collected.add(rowA);
    expect(focusReturn.toTrigger()).toBe(false);
    focusReturn.restore();
    expect(document.activeElement).toBe(list);

    // When the list is also collected, restore falls back to main.
    collected.add(list);
    focusReturn.afterTrigger();
    expect(document.activeElement).toBe(main);
  } finally {
    globalThis.WeakRef = OriginalWeakRef;
  }
});

it.each(["reversed", "removed"])("stops following a %s pane before the next unrelated anchor move", (end) => {
  let notify!: () => void;
  const observe = vi.fn();
  const disconnect = vi.fn();
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: () => void) { notify = callback; }
    observe = observe;
    disconnect = disconnect;
  });
  try {
    const trigger = document.createElement("button");
    const pane = document.createElement("aside");
    pane.setAttribute("data-closing", "");
    const host = document.createElement("div");
    document.body.append(host);
    host.append(trigger, pane);
    const close = vi.fn();
    const view = render(<Menu x={20} y={20} label="Git actions" trigger={trigger} followExit={pane} items={items} onClose={close} />);
    expect(observe).toHaveBeenCalledWith(pane);
    if (end === "removed") pane.remove();
    else pane.removeAttribute("data-closing");
    act(notify);
    expect(close).not.toHaveBeenCalled();
    vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue(new DOMRect(50, 0, 0, 0));
    act(notify);
    expect(close).toHaveBeenCalledOnce();
    expect(trigger).toHaveFocus();
    view.unmount();
    expect(disconnect).toHaveBeenCalled();
    host.remove();
  } finally {
    vi.unstubAllGlobals();
  }
});
