import { fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../state/ui";
import { Toasts } from "./Toasts";

beforeEach(() => {
  useUi.setState({ toasts: [] });
});

afterEach(() => {
  vi.useRealTimers();
});

// Note: Toasts renders the toast stack; dialogs shown in the toasts frame are covered by their own dialog tests.
it("toasts: leads each kind with its icon and marks failures as assertive alerts", () => {
  render(<Toasts />);
  act(() => {
    useUi.getState().pushToast("Project icon picker needs you", "needs");
    useUi.getState().pushToast("Fix login redirect finished", "done");
    useUi.getState().pushToast("Flaky E2E shard failed", "failed");
  });
  const [needs, done, failed] = screen.getAllByText(/needs you|finished|failed/).map((n) => n.parentElement!);
  expect(needs!.querySelector(".toast-dot")).not.toBeNull();
  expect(done!.querySelector("svg")).not.toBeNull();
  expect(done!.querySelector(".toast-failed, .toast-dot")).toBeNull();
  expect(failed!.querySelector(".toast-failed")).not.toBeNull();
  expect(failed).toHaveAttribute("role", "alert");
  expect(failed).not.toHaveAttribute("aria-live");
  expect(done).not.toHaveAttribute("role", "alert");

  act(() => {
    useUi.setState({ toasts: [] });
    useUi.getState().pushToast("Link copied", "copied");
    useUi.getState().pushToast("Plain");
  });
  const [copied, plain] = screen.getAllByText(/Link copied|Plain/).map((n) => n.parentElement!);
  expect(copied!.querySelector("svg")).not.toBeNull();
  expect(copied!.querySelector(".toast-failed, .toast-dot")).toBeNull();
  expect(plain!.querySelector("svg, .toast-dot")).toBeNull();
});

it("toasts: runs a toast's action and closes the toast", () => {
  let ran = 0;
  render(<Toasts />);
  act(() => useUi.getState().pushToast("Task “Nightly review” finished.", "done", { label: "View", run: () => { ran += 1; } }));
  act(() => screen.getByRole("button", { name: "View" }).click());
  expect(ran).toBe(1);
  expect(screen.queryByText(/Nightly review/)).toBeNull();
});

it("toasts: keeps a busy toast with its spinner until the work ends", () => {
  vi.useFakeTimers();
  render(<Toasts />);
  act(() => {
    useUi.getState().pushToast("Exporting transcript…", undefined, undefined, { busy: true });
  });
  const toast = screen.getByText("Exporting transcript…").parentElement!;
  expect(toast.querySelector(".spin")).not.toBeNull();
  act(() => vi.advanceTimersByTime(10_000));
  expect(screen.getByText("Exporting transcript…")).toBeVisible();
  act(() => useUi.getState().dismissToast(useUi.getState().toasts[0]!.id));
  expect(screen.queryByText("Exporting transcript…")).toBeNull();
});

it("toasts: caps at 3 (preserving busy), deduplicates active messages, supports close, and pauses on hover/focus", () => {
  vi.useFakeTimers();
  const clearSpy = vi.spyOn(globalThis, "clearTimeout");
  render(<Toasts />);
  act(() => {
    const ui = useUi.getState();
    ui.pushToast("Busy export", undefined, undefined, { busy: true });
    ui.pushToast("First", "done"); ui.pushToast("Second", "done"); ui.pushToast("Second", "done");
  });
  expect(useUi.getState().toasts.map((t) => t.text)).toEqual(["Busy export", "First", "Second"]);
  act(() => { useUi.getState().pushToast("Third", "done"); });
  expect(useUi.getState().toasts.map((t) => t.text)).toEqual(["Busy export", "Second", "Third"]);
  const thirdEl = screen.getByText("Third").parentElement!;
  fireEvent.pointerEnter(thirdEl); act(() => vi.advanceTimersByTime(3000));
  act(() => { useUi.getState().pushToast("Third", "done"); });
  act(() => vi.advanceTimersByTime(5000)); expect(screen.getByText("Third")).toBeVisible();
  fireEvent.pointerLeave(thirdEl);
  act(() => vi.advanceTimersByTime(3500)); expect(screen.getByText("Third")).toBeVisible();
  act(() => vi.advanceTimersByTime(600)); expect(screen.queryByText("Third")).toBeNull();
  act(() => { useUi.getState().pushToast("Closable", "done"); });
  const closeBtn = screen.getByRole("button", { name: "Dismiss Closable" });
  fireEvent.focus(closeBtn); act(() => vi.advanceTimersByTime(5000)); expect(screen.getByText("Closable")).toBeVisible();
  fireEvent.blur(closeBtn); clearSpy.mockClear(); fireEvent.click(closeBtn);
  expect(screen.queryByText("Closable")).toBeNull(); expect(clearSpy).toHaveBeenCalled();
});
