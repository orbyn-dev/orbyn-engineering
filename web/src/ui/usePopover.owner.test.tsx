import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { beforeAll, expect, it, vi } from "vitest";
import { NativeSelect } from "./native/NativeSelect";
import { usePopover } from "./usePopover";

beforeAll(() => {
  // Shared cleanup resets hash to empty; establish that fragment without queuing a route event.
  const url = new URL(window.location.href);
  url.hash = "#";
  window.history.replaceState(window.history.state, "", url);
});

function Pop({ label, anchor, onClose, children, active = true, closing = false, rootKey }: { label: string; anchor: () => HTMLElement | null; onClose(): void; children?: ReactNode; active?: boolean; closing?: boolean; rootKey?: string }) {
  const root = useRef<HTMLDivElement>(null);
  usePopover({ kind: "fields", root, trigger: anchor, onClose, active, closing });
  return (
    <div key={rootKey} ref={root} role="dialog" aria-label={label}>
      <button>{`${label} inside`}</button>
      {children}
    </div>
  );
}

it("keeps keyboard selection through an outer popover’s entrance but dismisses on layout resize", () => {
  let notify!: () => void;
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: () => void) { notify = callback; }
    observe() {}
    disconnect() {}
  });
  try {
    const change = vi.fn();
    render(<Pop label="Parent" anchor={() => null} onClose={() => undefined}>
      <NativeSelect options={[{ value: "fast", label: "Fast" }, { value: "balanced", label: "Balanced" }]} value="fast" onChange={change} ariaLabel="Plan step" />
    </Pop>);
    const trigger = screen.getByRole("button", { name: "Plan step" });
    let rect = new DOMRect(600.23, 247.72, 338, 26);
    const finishScale = vi.fn(() => { rect = new DOMRect(600, 248, 338, 26); });
    const finishTranslate = vi.fn();
    const finishOther = vi.fn();
    const owner = trigger.parentElement!;
    owner.dataset.popoverEntrance = "";
    Object.defineProperty(owner, "getAnimations", { value: () => [
      { transitionProperty: "scale", finish: finishScale },
      { transitionProperty: "translate", finish: finishTranslate },
      { transitionProperty: "opacity", finish: finishOther },
      { animationName: "pulse", finish: finishOther },
    ] });
    vi.spyOn(trigger, "getBoundingClientRect").mockImplementation(() => rect);
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    expect(finishScale).toHaveBeenCalledOnce();
    expect(finishTranslate).toHaveBeenCalledOnce();
    expect(finishOther).not.toHaveBeenCalled();
    expect(screen.getByRole("listbox")).toHaveStyle({ left: "600px", top: "280px" });
    act(notify);
    expect(screen.getByRole("option", { name: "Fast" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });
    expect(change).toHaveBeenCalledWith("balanced");
    expect(trigger).toHaveFocus();

    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    rect = new DOMRect(600, 248, 400, 26);
    act(notify);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(trigger).toHaveFocus();
    expect(change).toHaveBeenCalledTimes(1);
  } finally {
    vi.unstubAllGlobals();
  }
});

function Page({ closeA, withOther }: { closeA(): void; withOther: boolean }) {
  const [inner, setInner] = useState(false);
  const triggerInner = useRef<HTMLButtonElement>(null);
  const triggerOther = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={triggerOther}>other trigger</button>
      <Pop label="A" anchor={() => null} onClose={closeA}>
        <button ref={triggerInner} onClick={() => setInner(true)}>
          open inner
        </button>
      </Pop>
      {inner ? <Pop label="Inner" anchor={() => triggerInner.current} onClose={() => setInner(false)} /> : null}
      {withOther ? <Pop label="Other" anchor={() => triggerOther.current} onClose={() => undefined} /> : null}
    </>
  );
}

it("stays open for a press inside a popover opened from it", async () => {
  const closeA = vi.fn();
  const user = userEvent.setup();
  render(<Page closeA={closeA} withOther={false} />);
  await user.click(screen.getByRole("button", { name: "open inner" }));
  fireEvent.pointerDown(screen.getByRole("button", { name: "Inner inside" }));
  expect(closeA).not.toHaveBeenCalled();
});

it("closes for a press inside a second popover that was not opened from it", () => {
  const closeA = vi.fn();
  render(<Page closeA={closeA} withOther />);
  fireEvent.pointerDown(screen.getByRole("button", { name: "Other inside" }));
  expect(closeA).toHaveBeenCalled();
});

function NestedContent() {
  const [inner, setInner] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={trigger} onClick={() => setInner(true)}>open nested</button>
      {inner ? createPortal(<Pop label="Nested" anchor={() => trigger.current} onClose={() => setInner(false)} />, document.body) : null}
    </>
  );
}

function NestedPage({ closeA, revision }: { closeA(): void; revision: number }) {
  return (
    <Pop label="A" anchor={() => null} onClose={closeA}>
      <span>{revision}</span>
      <NestedContent />
    </Pop>
  );
}

it("returns Escape to the nested trigger without leaving its parent", async () => {
  const closeA = vi.fn();
  const user = userEvent.setup();
  render(<NestedPage closeA={closeA} revision={0} />);
  const trigger = screen.getByRole("button", { name: "open nested" });
  await user.click(trigger);
  screen.getByRole("button", { name: "Nested inside" }).focus();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Nested" })).toBeNull();
  expect(trigger).toHaveFocus();
  expect(closeA).not.toHaveBeenCalled();
});

it("keeps a nested portal's owner through an ancestor render, so pressing it does not close the parent", async () => {
  const closeA = vi.fn();
  const user = userEvent.setup();
  const view = render(<NestedPage closeA={closeA} revision={0} />);
  await user.click(screen.getByRole("button", { name: "open nested" }));
  const parent = screen.getByRole("dialog", { name: "A" });
  const nested = screen.getByRole("dialog", { name: "Nested" });
  expect(nested).toHaveAttribute("data-popover-owner", parent.getAttribute("data-popover-root"));
  expect(closeA, "opening the nested portal keeps its parent open").not.toHaveBeenCalled();

  view.rerender(<NestedPage closeA={closeA} revision={1} />);
  expect(closeA, "the ancestor render keeps its parent open").not.toHaveBeenCalled();
  expect(nested, "ownership survives before the nested pointer press").toHaveAttribute("data-popover-owner", parent.getAttribute("data-popover-root"));
  fireEvent.pointerDown(screen.getByRole("button", { name: "Nested inside" }));
  expect(closeA).not.toHaveBeenCalled();
  expect(nested).toHaveAttribute("data-popover-owner", parent.getAttribute("data-popover-root"));
});

function OwnedRoot({ close, active = true, closing = false, rootKey }: { close(): void; active?: boolean; closing?: boolean; rootKey?: string }) {
  const trigger = useRef<HTMLButtonElement>(null);
  return (
    <>
      <Pop label="Owner" anchor={() => null} onClose={() => undefined}>
        <button ref={trigger}>owned trigger</button>
      </Pop>
      <Pop label="Owned" anchor={() => trigger.current} onClose={close} active={active} closing={closing} rootKey={rootKey} />
    </>
  );
}

it("clears markers and listeners while inactive, then restores ownership when reactivated", () => {
  const close = vi.fn();
  const view = render(<OwnedRoot close={close} />);
  const element = screen.getByRole("dialog", { name: "Owned" });
  const owner = screen.getByRole("dialog", { name: "Owner" }).getAttribute("data-popover-root");
  expect(element).toHaveAttribute("data-popover-root");
  expect(element).toHaveAttribute("data-popover-owner", owner);
  view.rerender(<OwnedRoot close={close} active={false} />);
  expect(element).not.toHaveAttribute("data-popover-root");
  expect(element).not.toHaveAttribute("data-popover-owner");
  fireEvent.pointerDown(document.body);
  expect(close).not.toHaveBeenCalled();
  view.rerender(<OwnedRoot close={close} />);
  expect(element).toHaveAttribute("data-popover-root");
  expect(element).toHaveAttribute("data-popover-owner", owner);
});

it("releases a replaced root and cleans the current root on unmount", () => {
  const close = vi.fn();
  const view = render(<OwnedRoot close={close} rootKey="first" />);
  const previous = screen.getByRole("dialog", { name: "Owned" });
  const id = previous.getAttribute("data-popover-root");
  const owner = previous.getAttribute("data-popover-owner");
  view.rerender(<OwnedRoot close={close} rootKey="second" />);
  const current = screen.getByRole("dialog", { name: "Owned" });
  expect(current).not.toBe(previous);
  expect(previous).not.toHaveAttribute("data-popover-root");
  expect(previous).not.toHaveAttribute("data-popover-owner");
  expect(current).toHaveAttribute("data-popover-root", id);
  expect(current).toHaveAttribute("data-popover-owner", owner);
  view.unmount();
  expect(current).not.toHaveAttribute("data-popover-root");
  expect(current).not.toHaveAttribute("data-popover-owner");
});

it("keeps live markers through StrictMode effect replay and clears them on unmount", () => {
  const view = render(<StrictMode><OwnedRoot close={() => undefined} /></StrictMode>);
  const element = screen.getByRole("dialog", { name: "Owned" });
  const owner = screen.getByRole("dialog", { name: "Owner" }).getAttribute("data-popover-root");
  expect(element).toHaveAttribute("data-popover-root");
  expect(element).toHaveAttribute("data-popover-owner", owner);
  view.unmount();
  expect(element).not.toHaveAttribute("data-popover-root");
  expect(element).not.toHaveAttribute("data-popover-owner");
});

it("keeps closing markers while dismiss listeners are inactive, then clears them on unmount", () => {
  const close = vi.fn();
  const view = render(<OwnedRoot close={close} />);
  const element = screen.getByRole("dialog", { name: "Owned" });
  const id = element.getAttribute("data-popover-root");
  const owner = element.getAttribute("data-popover-owner");
  view.rerender(<OwnedRoot close={close} closing />);
  expect(element).toHaveAttribute("data-popover-root", id);
  expect(element).toHaveAttribute("data-popover-owner", owner);
  fireEvent.pointerDown(document.body);
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(close).not.toHaveBeenCalled();
  view.unmount();
  expect(element).not.toHaveAttribute("data-popover-root");
  expect(element).not.toHaveAttribute("data-popover-owner");
});

it("does not erase markers that another hook owns when it unmounts", () => {
  const view = render(<Pop label="A" anchor={() => null} onClose={() => undefined} />);
  const element = screen.getByRole("dialog", { name: "A" });
  element.setAttribute("data-popover-root", "another-root");
  element.setAttribute("data-popover-owner", "another-owner");
  view.unmount();
  expect(element).toHaveAttribute("data-popover-root", "another-root");
  expect(element).toHaveAttribute("data-popover-owner", "another-owner");
});

function MovingTrigger({ owner, closeA, closeB }: { owner: "A" | "B" | "outside"; closeA(): void; closeB(): void }) {
  const first = useRef<HTMLButtonElement>(null);
  const second = useRef<HTMLButtonElement>(null);
  const outer = useRef<HTMLButtonElement>(null);
  return (
    <>
      <Pop label="A" anchor={() => null} onClose={closeA}>
        <button ref={first}>A trigger</button>
      </Pop>
      <Pop label="B" anchor={() => null} onClose={closeB}>
        <button ref={second}>B trigger</button>
      </Pop>
      <button ref={outer}>outside trigger</button>
      <Pop label="Child" anchor={() => owner === "A" ? first.current : owner === "B" ? second.current : outer.current} onClose={() => undefined} />
    </>
  );
}

it("changes owner from A to B and removes it when the trigger moves outside", () => {
  const closeA = vi.fn();
  const closeB = vi.fn();
  const view = render(<MovingTrigger owner="A" closeA={closeA} closeB={closeB} />);
  const parent = screen.getByRole("dialog", { name: "A" });
  const other = screen.getByRole("dialog", { name: "B" });
  const child = screen.getByRole("dialog", { name: "Child" });
  expect(child).toHaveAttribute("data-popover-owner", parent.getAttribute("data-popover-root"));
  view.rerender(<MovingTrigger owner="B" closeA={closeA} closeB={closeB} />);
  expect(child).toHaveAttribute("data-popover-owner", other.getAttribute("data-popover-root"));
  fireEvent.pointerDown(screen.getByRole("button", { name: "Child inside" }));
  expect(closeA).toHaveBeenCalledOnce();
  expect(closeB).not.toHaveBeenCalled();
  view.rerender(<MovingTrigger owner="outside" closeA={closeA} closeB={closeB} />);
  expect(child).not.toHaveAttribute("data-popover-owner");
  fireEvent.pointerDown(screen.getByRole("button", { name: "Child inside" }));
  expect(closeB).toHaveBeenCalledOnce();
});

it("keeps dismiss stable and avoids redundant DOM attribute writes on re-renders", () => {
  const handles: ReturnType<typeof usePopover>[] = [];
  function StablePop({ tick }: { tick: number }) {
    const root = useRef<HTMLDivElement>(null);
    const handle = usePopover({ kind: "fields", root, onClose: () => undefined });
    handles.push(handle);
    return (
      <div ref={root} role="dialog" aria-label="Stable">
        <span>{tick}</span>
      </div>
    );
  }

  const view = render(<StablePop tick={0} />);
  const element = screen.getByRole("dialog", { name: "Stable" });
  const setAttr = vi.spyOn(element, "setAttribute");
  const removeAttr = vi.spyOn(element, "removeAttribute");

  view.rerender(<StablePop tick={1} />);
  view.rerender(<StablePop tick={2} />);

  expect(handles[1]).toBe(handles[0]);
  expect(handles[2]).toBe(handles[0]);
  expect(handles[1]?.dismiss).toBe(handles[0]?.dismiss);
  expect(setAttr).not.toHaveBeenCalled();
  expect(removeAttr).not.toHaveBeenCalled();
});

it("does not invoke trigger() during render while preserving Escape, Tab, and outside-click focus return", () => {
  vi.useFakeTimers();
  let rendering = false;
  let triggerCallsDuringRender = 0;

  function RenderPurePopover() {
    rendering = true;
    try {
      const [open, setOpen] = useState(false);
      const root = useRef<HTMLDivElement>(null);
      const triggerRef = useRef<HTMLButtonElement>(null);
      usePopover({
        kind: "readonly",
        root,
        active: open,
        trigger: () => {
          if (rendering) triggerCallsDuringRender += 1;
          return triggerRef.current;
        },
        onClose: () => setOpen(false),
      });
      return (
        <main>
          <button ref={triggerRef} type="button" onClick={() => setOpen(true)}>
            open
          </button>
          {open ? (
            <div ref={root} role="dialog" aria-label="RenderPure">
              <button type="button">inside</button>
            </div>
          ) : null}
          <button type="button">next</button>
          <p id="non-focusable">plain</p>
        </main>
      );
    } finally {
      rendering = false;
    }
  }

  try {
    render(<RenderPurePopover />);
    const trigger = screen.getByRole("button", { name: "open" });

    // Escape returns focus to trigger.
    trigger.focus();
    fireEvent.click(trigger);
    screen.getByRole("button", { name: "inside" }).focus();
    fireEvent.keyDown(screen.getByRole("button", { name: "inside" }), { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "RenderPure" })).toBeNull();
    expect(trigger).toHaveFocus();

    // Tab moves focus to the next element after trigger.
    fireEvent.click(trigger);
    screen.getByRole("button", { name: "inside" }).focus();
    fireEvent.keyDown(screen.getByRole("button", { name: "inside" }), { key: "Tab" });
    expect(screen.queryByRole("dialog", { name: "RenderPure" })).toBeNull();
    expect(screen.getByRole("button", { name: "next" })).toHaveFocus();

    // Outside click on a non-focusable element returns focus to trigger.
    trigger.focus();
    fireEvent.click(trigger);
    screen.getByRole("button", { name: "inside" }).focus();
    fireEvent.pointerDown(document.getElementById("non-focusable")!);
    vi.advanceTimersByTime(1);
    expect(screen.queryByRole("dialog", { name: "RenderPure" })).toBeNull();
    expect(trigger).toHaveFocus();

    expect(triggerCallsDuringRender).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});

it("resolves nested popover ownership without document.querySelector walks", async () => {
  const closeA = vi.fn();
  const user = userEvent.setup();
  render(<NestedPage closeA={closeA} revision={0} />);
  await user.click(screen.getByRole("button", { name: "open nested" }));

  const querySpy = vi.spyOn(document, "querySelector");
  try {
    const insideNested = screen.getByRole("button", { name: "Nested inside" });
    fireEvent.pointerDown(insideNested);
    fireEvent.keyDown(insideNested, { key: "a" });
    expect(closeA).not.toHaveBeenCalled();
    expect(querySpy).not.toHaveBeenCalled();
  } finally {
    querySpy.mockRestore();
  }
});
