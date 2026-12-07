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
