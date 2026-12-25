import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Collapsible } from "./Collapsible";

afterEach(() => {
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
