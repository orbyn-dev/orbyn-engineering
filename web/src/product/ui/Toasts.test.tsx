import { render, screen } from "@testing-library/react";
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
it("toasts: leads a thread notice with a dot, finished/copied with icons, a failure with a red cross, and a plain toast with none", () => {
  render(<Toasts />);
  act(() => {
    useUi.getState().pushToast("Project icon picker needs you", "needs");
    useUi.getState().pushToast("Fix login redirect finished", "done");
    useUi.getState().pushToast("Flaky E2E shard failed", "failed");
    useUi.getState().pushToast("Link copied", "copied");
    useUi.getState().pushToast("Plain");
  });
  const [needs, done, failed, copied, plain] = screen
    .getAllByText(/needs you|finished|failed|Link copied|Plain/)
    .map((node) => node.parentElement!);
  expect(needs!.querySelector(".toast-dot")).not.toBeNull();
  expect(done!.querySelector("svg")).not.toBeNull();
  expect(done!.querySelector(".toast-failed, .toast-dot")).toBeNull();
  expect(failed!.querySelector(".toast-failed")).not.toBeNull();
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
