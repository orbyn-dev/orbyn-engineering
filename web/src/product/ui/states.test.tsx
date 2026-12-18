import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, it, vi, expect } from "vitest";
import { ApiFailure, NETWORK_ERROR } from "../../api/client";
import { MOTION } from "../../lib/motion";
import { ErrorState, Loading, Splash } from "./states";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("draws the static skeleton only after the wait, with the label read at once", () => {
  const { container } = render(<Loading label="Loading usage" rows={3} />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading usage");
  expect(container.querySelectorAll(".skeleton")).toHaveLength(0);
  act(() => vi.advanceTimersByTime(MOTION.wait));
  expect(container.querySelectorAll(".skeleton")).toHaveLength(3);
});

it("draws the 64 px splash mark only after the wait, with the label read at once", () => {
  const { container } = render(<Splash label="Connecting to Orbyn" />);
  expect(screen.getByRole("status")).toHaveTextContent("Connecting to Orbyn");
  expect(container.querySelector("svg.logo")).toBeNull();
  act(() => vi.advanceTimersByTime(MOTION.wait));
  expect(container.querySelector("svg.logo")).toHaveAttribute("data-logo", "64");
  expect(screen.getByRole("status")).toHaveClass("sr-only");
  act(() => vi.advanceTimersByTime(2000 - MOTION.wait));
  expect(screen.getByRole("status")).toHaveClass("launch-stage");
});

it("thread-empty: a thread that is loading draws four still bars after the wait, and one that failed to load says what failed with the service's words and Retry", () => {
  const { container, unmount } = render(<Loading label="Loading thread" />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading thread");
  expect(container.querySelectorAll(".skeleton")).toHaveLength(0);
  act(() => vi.advanceTimersByTime(MOTION.wait));
  expect(container.querySelectorAll(".skeleton")).toHaveLength(4);
  unmount();
  const retry = vi.fn();
  render(<ErrorState title="Couldn't load this thread" failure={new ApiFailure(NETWORK_ERROR, "Failed to fetch", 0)} onRetry={retry} />);
  const alert = screen.getByRole("alert");
  expect(within(alert).getByText("Couldn't load this thread")).toBeVisible();
  expect(within(alert).getByText("Check that the Orbyn service is running.")).toBeVisible();
  fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
  expect(retry).toHaveBeenCalledOnce();
});

it("omits ErrorState details for blank or generic failure codes and shows them for specific codes", () => {
  for (const code of ["", "   ", "unknown", "http_error", NETWORK_ERROR]) {
    const { container, unmount } = render(
      <ErrorState title="Couldn't load" failure={new ApiFailure(code, "Request failed", 500)} />,
    );
    expect(container.querySelector("details")).toBeNull();
    unmount();
  }

  const { container } = render(
    <ErrorState title="Couldn't load" failure={new ApiFailure("rate_limited", "Too many requests", 429)} />,
  );
  const details = container.querySelector("details");
  expect(details).not.toBeNull();
  expect(within(details!).getByText("Details")).toBeInTheDocument();
  expect(within(details!).getByText("rate_limited")).toBeInTheDocument();
});
