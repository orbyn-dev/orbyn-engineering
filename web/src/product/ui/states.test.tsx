import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, it, vi, expect } from "vitest";
import { ApiFailure, NETWORK_ERROR } from "../../api/client";
import { MOTION } from "../../lib/motion";
import { setViewportWidth } from "../../test-support";
import { Empty, ErrorState, Loading, NarrowBack, Splash } from "./states";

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

it("renders semantic h1 data-page-title only when heading='h1' is passed to ErrorState or Empty", () => {
  const { rerender } = render(
    <>
      <ErrorState title="Inline error" failure={new ApiFailure("network", "Offline", 0)} />
      <Empty title="Inline empty" />
    </>,
  );
  expect(screen.queryByRole("heading", { level: 1 })).toBeNull();

  rerender(
    <>
      <ErrorState heading="h1" title="Can't reach Orbyn" failure={new ApiFailure(NETWORK_ERROR, "Offline", 0)} />
      <Empty heading="h1" title="Page not found" />
    </>,
  );
  const headings = screen.getAllByRole("heading", { level: 1 });
  expect(headings.map((h) => h.textContent)).toEqual(["Can't reach Orbyn", "Page not found"]);
  for (const h of headings) {
    expect(h).toHaveAttribute("data-page-title");
    expect(h).toHaveAttribute("tabindex", "-1");
  }
});

it("labels NarrowBack for plugins, pulls, issues, skills, and default threads on phone (UX-145)", () => {
  setViewportWidth(390);
  try {
    const cases = [
      { to: { name: "plugins" as const }, label: "Back to plugins", href: "#/plugins" },
      { to: { name: "pulls" as const }, label: "Back to pull requests", href: "#/pulls" },
      { to: { name: "issues" as const }, label: "Back to Issues", href: "#/issues" },
      { to: { name: "skills" as const }, label: "Back to skills", href: "#/skills" },
      { to: undefined, label: "Back to threads", href: "#/" },
    ];
    for (const item of cases) {
      const { unmount } = render(<NarrowBack to={item.to} />);
      const link = screen.getByRole("link", { name: item.label });
      expect(link).toHaveAttribute("href", item.href);
      expect(link).toHaveAttribute("title", item.label);
      unmount();
    }
  } finally {
    setViewportWidth(1200);
  }
});
