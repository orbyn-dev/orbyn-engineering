import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { Collapsible } from "./Collapsible";
import { captureFocusReturn, tabbables } from "./focusReturn";
import { forgetOpenState, OpenStateScope, useOpenControl } from "./openState";

afterEach(() => {
  forgetOpenState();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("flushes the collapsed grid state before clearing data-collapsed on open and hides after close", () => {
  vi.useFakeTimers();
  let frameCb: FrameRequestCallback | undefined;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
    frameCb = cb;
    return 1;
  });
  const computed = vi.spyOn(window, "getComputedStyle");

  const { container } = render(
    <Collapsible summary="Details">
      <pre>wide content</pre>
    </Collapsible>,
  );

  const panel = container.querySelector<HTMLElement>(".collapsible-panel")!;
  expect(panel).toHaveAttribute("hidden");
  expect(panel.querySelector(".collapsible-panel-inner")).not.toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Details" }));
  expect(panel).not.toHaveAttribute("hidden");
  expect(panel).toHaveAttribute("data-collapsed");
  expect(computed).toHaveBeenCalledWith(panel);

  act(() => {
    frameCb?.(16);
  });
  expect(panel).not.toHaveAttribute("data-collapsed");

  fireEvent.click(screen.getByRole("button", { name: "Details" }));
  expect(panel).toHaveAttribute("data-collapsed");
  act(() => {
    vi.advanceTimersByTime(200);
  });
  expect(panel).not.toHaveAttribute("data-collapsed");
  expect(panel).toHaveAttribute("hidden");
});

it("settles immediately on close when transitionDuration is 0s (reduced motion)", () => {
  vi.useFakeTimers();
  const originalMatchMedia = window.matchMedia;
  window.matchMedia = (query: string): MediaQueryList => ({
    matches: query === "(prefers-reduced-motion: reduce)",
    media: query,
    onchange: null,
    addEventListener() {},
    removeEventListener() {},
    addListener() {},
    removeListener() {},
    dispatchEvent: () => false,
  });
  try {
    const { container } = render(
      <Collapsible summary="Reduced" defaultOpen>
        <p>content</p>
      </Collapsible>,
    );

    const panel = container.querySelector<HTMLElement>(".collapsible-panel")!;
    panel.style.transitionDuration = "0s";
    expect(panel).not.toHaveAttribute("hidden");

    fireEvent.click(screen.getByRole("button", { name: "Reduced" }));
    expect(panel).toHaveAttribute("hidden");
    expect(panel).not.toHaveAttribute("data-collapsed");
  } finally {
    window.matchMedia = originalMatchMedia;
  }
});

it("does not rebind reveal-setting listener when onOpenChange changes identity", () => {
  const first = vi.fn();
  const second = vi.fn();
  const { container, rerender } = render(
    <Collapsible summary="Setting" onOpenChange={first}>
      <p>body</p>
    </Collapsible>,
  );

  const root = container.firstElementChild as HTMLElement;
  const addSpy = vi.spyOn(root, "addEventListener");
  const removeSpy = vi.spyOn(root, "removeEventListener");

  rerender(
    <Collapsible summary="Setting" onOpenChange={second}>
      <p>body</p>
    </Collapsible>,
  );

  expect(addSpy).not.toHaveBeenCalledWith("reveal-setting", expect.any(Function));
  expect(removeSpy).not.toHaveBeenCalledWith("reveal-setting", expect.any(Function));

  fireEvent(root, new Event("reveal-setting"));
  expect(first).not.toHaveBeenCalled();
  expect(second).toHaveBeenCalledWith(true);
});

function mockReducedMotion(matches: boolean) {
  const original = window.matchMedia;
  window.matchMedia = (query: string): MediaQueryList => ({
    matches: matches && query === "(prefers-reduced-motion: reduce)",
    media: query,
    onchange: null,
    addEventListener() {},
    removeEventListener() {},
    addListener() {},
    removeListener() {},
    dispatchEvent: () => false,
  });
  return () => {
    window.matchMedia = original;
  };
}

function flushAnimationFrames() {
  let frameCb: FrameRequestCallback | undefined;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
    frameCb = cb;
    return 1;
  });
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {
    frameCb = undefined;
  });
  return () => {
    const cb = frameCb;
    frameCb = undefined;
    if (cb) act(() => cb(16));
  };
}

it("marks closing panel inert immediately so Tab and Shift+Tab skip links during close and after settle", async () => {
  const user = userEvent.setup();
  const { container } = render(
    <>
      <Collapsible summary="Details" defaultOpen>
        <a href="#fixture">Synthetic link</a>
      </Collapsible>
      <button type="button">After</button>
    </>,
  );

  const summary = screen.getByRole("button", { name: "Details" });
  const after = screen.getByRole("button", { name: "After" });
  const link = screen.getByRole("link", { name: "Synthetic link" });
  const panel = document.getElementById(summary.getAttribute("aria-controls")!)!;
  panel.style.transitionDuration = "0.2s";

  expect(panel).not.toHaveAttribute("inert");
  expect(panel.hidden).toBe(false);
  expect(tabbables(container)).toEqual([summary, link, after]);

  summary.focus();
  await user.tab();
  expect(link).toHaveFocus();
  await user.tab({ shift: true });
  expect(summary).toHaveFocus();

  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  fireEvent.click(summary);
  expect(summary).toHaveAttribute("aria-expanded", "false");
  expect(summary).toHaveFocus();
  expect(panel).toHaveAttribute("data-collapsed");
  expect(panel.hidden).toBe(false);
  expect(panel).toHaveAttribute("inert");

  // During the closing window, inert excludes the link from sequential focus navigation in both directions.
  expect(tabbables(container)).toEqual([summary, after]);
  captureFocusReturn(summary).afterTrigger();
  expect(after).toHaveFocus();
  captureFocusReturn(after).beforeTrigger();
  expect(summary).toHaveFocus();

  // After settle, hidden + inert remain enforced and userEvent Tab / Shift+Tab skip the hidden link.
  act(() => {
    vi.advanceTimersByTime(200);
  });
  vi.useRealTimers();
  expect(panel).toHaveAttribute("hidden");
  expect(panel).toHaveAttribute("inert");
  expect(panel).not.toHaveAttribute("data-collapsed");

  summary.focus();
  await user.tab();
  expect(after).toHaveFocus();
  await user.tab({ shift: true });
  expect(summary).toHaveFocus();
});

it("marks closing panel inert immediately under reduced motion even with nonzero fade duration", async () => {
  const restoreMedia = mockReducedMotion(true);
  const user = userEvent.setup();
  try {
    const { container } = render(
      <>
        <Collapsible summary="Reduced fade" defaultOpen>
          <a href="#reduced">Reduced link</a>
        </Collapsible>
        <button type="button">After</button>
      </>,
    );

    const summary = screen.getByRole("button", { name: "Reduced fade" });
    const after = screen.getByRole("button", { name: "After" });
    const panel = document.getElementById(summary.getAttribute("aria-controls")!)!;
    panel.style.transitionDuration = "0.12s";

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    summary.focus();
    fireEvent.click(summary);
    expect(summary).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("data-collapsed");
    expect(panel.hidden).toBe(false);
    expect(panel).toHaveAttribute("inert");
    expect(tabbables(container)).toEqual([summary, after]);

    act(() => {
      vi.advanceTimersByTime(120);
    });
    vi.useRealTimers();
    expect(panel).toHaveAttribute("hidden");
    expect(panel).toHaveAttribute("inert");
    expect(panel).not.toHaveAttribute("data-collapsed");

    await user.tab();
    expect(after).toHaveFocus();
    await user.tab({ shift: true });
    expect(summary).toHaveFocus();
  } finally {
    restoreMedia();
  }
});

it("removes inert on rapid reopen and keeps content reachable past the superseded close deadline", async () => {
  const runFrame = flushAnimationFrames();
  const user = userEvent.setup();
  const { container } = render(
    <>
      <Collapsible summary="Details" defaultOpen>
        <a href="#rapid">Rapid link</a>
      </Collapsible>
      <button type="button">After</button>
    </>,
  );

  const summary = screen.getByRole("button", { name: "Details" });
  const after = screen.getByRole("button", { name: "After" });
  const link = screen.getByRole("link", { name: "Rapid link" });
  const panel = document.getElementById(summary.getAttribute("aria-controls")!)!;
  panel.style.transitionDuration = "0.3s";

  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  summary.focus();
  fireEvent.click(summary);
  expect(panel).toHaveAttribute("data-collapsed");
  expect(panel).toHaveAttribute("inert");
  expect(panel.hidden).toBe(false);

  act(() => {
    vi.advanceTimersByTime(100);
  });
  fireEvent.click(summary);
  expect(summary).toHaveAttribute("aria-expanded", "true");
  expect(panel).not.toHaveAttribute("inert");
  expect(panel.hidden).toBe(false);

  // Advance past the old 300 ms close deadline and flush the opening animation frame.
  act(() => {
    vi.advanceTimersByTime(400);
  });
  runFrame();
  vi.useRealTimers();
  expect(panel).not.toHaveAttribute("inert");
  expect(panel).not.toHaveAttribute("data-collapsed");
  expect(panel.hidden).toBe(false);
  expect(tabbables(container)).toEqual([summary, link, after]);

  summary.focus();
  await user.tab();
  expect(link).toHaveFocus();
  after.focus();
  await user.tab({ shift: true });
  expect(link).toHaveFocus();
});

it("preserves a visible focus target on external collapse and self-collapse without stealing outside focus", () => {
  vi.useFakeTimers();
  function ControlledHost() {
    const [open, setOpen] = useState(true);
    return (
      <>
        <button type="button" onClick={() => setOpen(false)}>
          External collapse
        </button>
        <button type="button" onClick={() => setOpen(true)}>
          External expand
        </button>
        <Collapsible summary="Controlled" open={open} onOpenChange={setOpen}>
          <a href="#inside">Inside link</a>
          <button type="button" onClick={() => setOpen(false)}>
            Collapse from inside
          </button>
        </Collapsible>
        <button type="button">Outside target</button>
      </>
    );
  }

  const { container } = render(<ControlledHost />);
  const summary = screen.getByRole("button", { name: "Controlled" });
  const link = screen.getByRole("link", { name: "Inside link" });
  const insideClose = screen.getByRole("button", { name: "Collapse from inside" });
  const outside = screen.getByRole("button", { name: "Outside target" });
  const panel = document.getElementById(summary.getAttribute("aria-controls")!)!;

  // External collapse while focus is inside the body moves focus to the summary button.
  link.focus();
  expect(link).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "External collapse" }));
  expect(summary).toHaveAttribute("aria-expanded", "false");
  expect(panel).toHaveAttribute("inert");
  expect(summary).toHaveFocus();
  expect(document.activeElement).not.toBe(document.body);
  expect(tabbables(container)).not.toContain(link);

  // External expand removes inert and makes inner controls reachable again.
  fireEvent.click(screen.getByRole("button", { name: "External expand" }));
  expect(panel).not.toHaveAttribute("inert");
  expect(tabbables(container)).toContain(link);

  // Self-collapse from a button inside the body moves focus to the summary button.
  insideClose.focus();
  fireEvent.click(insideClose);
  expect(panel).toHaveAttribute("inert");
  expect(summary).toHaveFocus();

  // External collapse while focus is elsewhere must not steal focus.
  fireEvent.click(screen.getByRole("button", { name: "External expand" }));
  outside.focus();
  fireEvent.click(screen.getByRole("button", { name: "External collapse" }));
  expect(panel).toHaveAttribute("inert");
  expect(outside).toHaveFocus();
});

it("handles bulk open-state collapse and nested Collapsible collapse without dropping focus", () => {
  vi.useFakeTimers();
  function BulkAndNestedHost() {
    const [outerOpen, setOuterOpen] = useState(true);
    const { setMany } = useOpenControl();
    return (
      <>
        <button type="button" onClick={() => setMany(["inner-id"], false)}>
          Collapse all
        </button>
        <button type="button" onClick={() => setOuterOpen(false)}>
          Collapse outer
        </button>
        <Collapsible summary="Outer" open={outerOpen} onOpenChange={setOuterOpen}>
          <Collapsible summary="Inner" persistId="inner-id" defaultOpen>
            <a href="#nested">Nested link</a>
          </Collapsible>
        </Collapsible>
      </>
    );
  }

  render(
    <OpenStateScope value="thread-1">
      <BulkAndNestedHost />
    </OpenStateScope>,
  );

  const outerSummary = screen.getByRole("button", { name: "Outer" });
  const innerSummary = screen.getByRole("button", { name: "Inner" });
  const nestedLink = screen.getByRole("link", { name: "Nested link" });
  const outerPanel = document.getElementById(outerSummary.getAttribute("aria-controls")!)!;
  const innerPanel = document.getElementById(innerSummary.getAttribute("aria-controls")!)!;

  nestedLink.focus();
  fireEvent.click(screen.getByRole("button", { name: "Collapse all" }));
  expect(innerPanel).toHaveAttribute("inert");
  expect(innerSummary).toHaveFocus();

  // Collapsing the outer disclosure while focus sits on the inner summary moves focus to the outer summary.
  fireEvent.click(screen.getByRole("button", { name: "Collapse outer" }));
  expect(outerPanel).toHaveAttribute("inert");
  expect(outerSummary).toHaveFocus();
  expect(document.activeElement).not.toBe(document.body);
});
