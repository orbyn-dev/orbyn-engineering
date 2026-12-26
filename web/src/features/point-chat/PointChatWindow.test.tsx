import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Panel } from "./Panel";
import { PointChatWindow } from "./PointChatWindow";
import type { PointChatView } from "./model";

const view: PointChatView = {
  phase: "edit", picks: [{ label: "CSV export" }, { label: "Mapping", text: "Currency" }],
  selected: 0, destinations: [
    { label: "Billing › Export bug · Solo", notice: "Local until Send" },
    { label: "Billing › #release · Crew", notice: "Visible to members of #release after Send" },
  ],
};
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.useRealTimers(); });

it("keeps the prompt while reviewing picks and changing the audience, then confirms discard", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel view={view} act={send} />);
  const question = () => screen.getByLabelText("Question");
  expect(question()).toHaveFocus();
  fireEvent.change(question(), { target: { value: "Why?" } });
  fireEvent.click(screen.getByLabelText("Mapping"));
  expect(screen.getByText("Currency")).toBeVisible();
  fireEvent.click(screen.getByText("Remove text"));
  expect(send).toHaveBeenCalledWith({ kind: "text", enabled: false });
  rerender(<Panel view={{ ...view, includeText: false }} act={send} />);
  expect(screen.queryByText("Currency")).toBeNull();
  fireEvent.click(screen.getByText("Done"));
  fireEvent.click(screen.getByText(/Solo/));
  fireEvent.click(screen.getByText(/Crew/));
  expect(send).toHaveBeenLastCalledWith({ kind: "choose", index: 1 });
  rerender(<Panel view={{ ...view, selected: 1 }} act={send} />);
  expect(question()).toHaveValue("Why?");
  fireEvent.click(screen.getByText(/Crew/));
  const escape = () => fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  escape();
  expect(question()).toHaveFocus();
  escape();
  expect(screen.getByText("Keep editing")).toHaveFocus();
  escape();
  fireEvent.click(screen.getByText("Send"));
  expect(send).toHaveBeenLastCalledWith({ kind: "send", prompt: "Why?" });
});

it("blocks unavailable recipients and removes old preview content on expiry", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel act={send} view={{ ...view, prompt: "Compare",
    destinations: [{ label: "Crew", notice: "", reason: "Access changed" }] }} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Access changed");
  fireEvent.keyDown(screen.getByLabelText("Question"), { key: "Enter" });
  expect(send).not.toHaveBeenCalled();
  expect(screen.getByText("Add to draft")).toBeDisabled();
  fireEvent.click(screen.getByLabelText("Mapping"));
  rerender(<Panel act={send} view={{ ...view, phase: "expired", picks: [] }} />);
  expect(screen.queryByText("Currency")).toBeNull();
  fireEvent.click(screen.getByText("Retake"));
  expect(send).toHaveBeenCalledWith({ kind: "add" });
  rerender(<Panel act={send} view={view} />);
  expect(screen.getByLabelText("Question")).toHaveValue("Compare");
});

it("binds a private ordered channel before ready and releases it on close", () => {
  const session = "capture-session-123";
  let receive!: (event: unknown) => void;
  const invoke = vi.fn();
  const unregisterCallback = vi.fn();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke, unregisterCallback,
    transformCallback(handler: typeof receive) { receive = handler; return 1; } });
  const { unmount } = render(<PointChatWindow session={session} />);
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(invoke).toHaveBeenCalledWith("point_chat_action", { session, action: { kind: "ready" }, views: "__CHANNEL__:1" });
  act(() => receive({ index: 1, message: { ...view, selected: 1 } }));
  expect(screen.queryByLabelText("Question")).toBeNull();
  act(() => receive({ index: 0, message: view }));
  expect(screen.getByText(/Crew/)).toBeVisible();
  unmount();
  expect(unregisterCallback).toHaveBeenCalledWith(1);
});

it("offers retry and close if ready gets no response", () => {
  vi.useFakeTimers();
  const invoke = vi.fn();
  const transformCallback = vi.fn().mockReturnValueOnce(1).mockReturnValueOnce(2);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke, transformCallback });
  render(<PointChatWindow session="capture-session-123" />);
  act(() => vi.advanceTimersByTime(5000));
  fireEvent.click(screen.getByText("Try again"));
  expect(invoke).toHaveBeenLastCalledWith("point_chat_action", expect.objectContaining({ views: "__CHANNEL__:2" }));
  act(() => vi.advanceTimersByTime(5000));
  fireEvent.click(screen.getByText("Close"));
  expect(invoke).toHaveBeenLastCalledWith("point_chat_action", expect.objectContaining({ action: { kind: "discard" } }));
});

it("locks add and send until the next view arrives", () => {
  const send = vi.fn();
  render(<Panel view={{ ...view, prompt: "Why?" }} act={send} />);
  fireEvent.click(screen.getByText("Add another"));
  fireEvent.click(screen.getByText("Add another"));
  fireEvent.click(screen.getByText("Send"));
  expect(send).toHaveBeenCalledTimes(1);
  expect(send).toHaveBeenCalledWith({ kind: "add" });
});

it("retains the question across retry and exposes the current run without a second send", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel view={view} act={send} />);
  fireEvent.change(screen.getByLabelText("Question"), { target: { value: "Why?" } });
  fireEvent.click(screen.getByText("Send"));
  fireEvent.click(screen.getByText("Send"));
  expect(send).toHaveBeenCalledTimes(1);
  const result = { ...view, picks: [] };
  rerender(<Panel view={{ ...result, phase: "retry" }} act={send} />);
  expect(screen.getByText("Why?")).toBeVisible();
  fireEvent.click(screen.getByText("Try again"));
  expect(send).toHaveBeenLastCalledWith({ kind: "retry" });
  rerender(<Panel view={{ ...result, phase: "working" }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Working");
  rerender(<Panel view={{ ...result, phase: "approval" }} act={send} />);
  fireEvent.click(screen.getByText("Review request"));
  expect(send).toHaveBeenLastCalledWith({ kind: "open_thread" });
  rerender(<Panel view={{ ...result, phase: "reply", message: "Four columns" }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Four columns");
});

it.each(["Failed", "Stopped", "Queued", "Completed", "Sent", "Unconfirmed"] as const)("labels a terminal run %s without offering another send", (status) => {
  const result = { ...view, phase: "reply" as const, picks: [], status, message: "Open the conversation for details." };
  const { rerender } = render(<Panel view={result} act={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent(status);
  expect(screen.queryByText("Reply")).toBeNull();
  expect(screen.queryByText("Try again")).toBeNull();
  expect(screen.getByText("Open thread")).toBeVisible();
  rerender(<Panel view={{ ...result, collapsed: true }} act={vi.fn()} />);
  expect(screen.getByRole("button")).toHaveTextContent(status);
});
