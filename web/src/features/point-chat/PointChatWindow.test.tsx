import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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

it("keeps typing, paste and cancelling a desktop question on the Point and Chat bridge", async () => {
  const user = userEvent.setup();
  let receive!: (event: unknown) => void;
  const invoke = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke, unregisterCallback: vi.fn(), transformCallback(handler: typeof receive) { receive = handler; return 1; } });
  render(<PointChatWindow session="synthetic" />);
  act(() => receive({ index: 0, message: view }));
  const question = screen.getByLabelText("Question");
  await user.type(question, "Synthetic ");
  await user.paste("question");
  expect(question).toHaveValue("Synthetic question");
  await user.keyboard("{Escape}");
  await user.click(screen.getByRole("button", { name: "Discard" }));
  expect(invoke.mock.calls.map(([command, args]) => [command, args.action.kind])).toEqual([
    ["point_chat_action", "ready"], ["point_chat_action", "discard"],
  ]);
});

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

it("restores keyboard focus after the picker returns the same failure, so Escape still cancels", async () => {
  const user = userEvent.setup();
  const send = vi.fn();
  const failed = { ...view, picks: [], error: "Couldn’t select that area." };
  const { rerender } = render(<Panel view={failed} act={send} />);
  await user.tab();
  await user.tab();
  const retry = screen.getByText("Try again");
  expect(retry).toHaveFocus();
  await user.keyboard(" ");
  expect(send).toHaveBeenCalledWith({ kind: "add" });
  expect(retry).toBeDisabled();
  // Simulate WebKit dropping focus when the native picker hides the panel.
  const panel = screen.getByRole("main");
  panel.focus();
  panel.blur();
  expect(document.body).toHaveFocus();
  rerender(<Panel view={{ ...failed }} act={send} />);
  expect(retry).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(send).toHaveBeenLastCalledWith({ kind: "discard" });
});

it("closes an empty failed selection directly with Cancel", () => {
  const send = vi.fn();
  render(<Panel view={{ ...view, picks: [], error: "Couldn’t select that area." }} act={send} />);
  fireEvent.click(screen.getByText("Cancel"));
  expect(send).toHaveBeenCalledWith({ kind: "discard" });
});

it("keeps a typed question through Cancel after a failed replacement, then focuses the recovered draft", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel view={{ ...view, picks: [{ label: "CSV export" }] }} act={send} />);
  fireEvent.change(screen.getByLabelText("Question"), { target: { value: "Why?" } });
  fireEvent.click(screen.getByLabelText("Remove CSV export"));
  expect(send).toHaveBeenLastCalledWith({ kind: "remove", index: 0 });
  rerender(<Panel view={{ ...view, picks: [] }} act={send} />);
  expect(screen.getByText("Add a selection to send or add to draft. Your question stays here.")).toBeVisible();
  fireEvent.click(screen.getByText("Add selection"));
  expect(send).toHaveBeenLastCalledWith({ kind: "add" });
  const failed = { ...view, picks: [], error: "Couldn’t select that area." };
  rerender(<Panel view={failed} act={send} />);
  fireEvent.click(screen.getByText("Cancel"));
  expect(send).not.toHaveBeenCalledWith({ kind: "discard" });
  expect(screen.getByText("Keep editing")).toHaveFocus();
  fireEvent.click(screen.getByText("Keep editing"));
  fireEvent.click(screen.getByText("Try again"));
  rerender(<Panel view={{ ...failed, busy: true }} act={send} />);
  expect(screen.getByText("Try again")).toBeDisabled();
  const panel = screen.getByRole("main");
  panel.focus();
  expect(panel).toHaveFocus();
  rerender(<Panel view={view} act={send} />);
  expect(screen.getByLabelText("Question")).toHaveFocus();
  expect(screen.getByLabelText("Question")).toHaveValue("Why?");
  screen.getByText("Add another").focus();
  rerender(<Panel view={{ ...view, expiring: true }} act={send} />);
  expect(screen.getByText("Add another")).toHaveFocus();
});

it("keeps focus on a control chosen while a retry was pending", () => {
  const send = vi.fn();
  const failed = { ...view, picks: [], error: "Couldn’t select that area." };
  const { rerender } = render(<Panel view={failed} act={send} />);
  fireEvent.click(screen.getByText("Try again"));
  const setup = screen.getByText("Set up Point and Chat");
  setup.focus();
  rerender(<Panel view={{ ...failed }} act={send} />);
  expect(setup).toHaveFocus();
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

it("moves focus to Done after Remove text unmounts the button without stealing external focus", () => {
  const send = vi.fn();
  const { rerender } = render(<>
    <button type="button">Outside control</button>
    <Panel view={view} act={send} />
  </>);
  fireEvent.click(screen.getByLabelText("Mapping"));
  const removeText = screen.getByRole("button", { name: "Remove text" });
  removeText.focus();
  fireEvent.click(removeText);
  rerender(<>
    <button type="button">Outside control</button>
    <Panel view={{ ...view, includeText: false }} act={send} />
  </>);
  expect(screen.queryByRole("button", { name: "Remove text" })).toBeNull();
  expect(screen.getByRole("button", { name: "Done" })).toHaveFocus();

  // Do not steal focus when the user moved focus outside the panel before the update landed.
  rerender(<>
    <button type="button">Outside control</button>
    <Panel view={{ ...view, includeText: true }} act={send} />
  </>);
  const outside = screen.getByRole("button", { name: "Outside control" });
  fireEvent.click(screen.getByRole("button", { name: "Remove text" }));
  outside.focus();
  rerender(<>
    <button type="button">Outside control</button>
    <Panel view={{ ...view, includeText: false }} act={send} />
  </>);
  expect(outside).toHaveFocus();
});

it("returns focus to the active editor when adding another selection drops focus or disables Add another", () => {
  const send = vi.fn();
  const single = { ...view, picks: [{ label: "CSV export" }] };
  const { rerender } = render(<Panel view={single} act={send} />);
  const addAnother = screen.getByRole("button", { name: "Add another" });
  addAnother.focus();
  fireEvent.click(addAnother);
  expect(send).toHaveBeenCalledWith({ kind: "add" });
  // Simulate native picker hiding the panel and dropping focus to document.body.
  const panel = screen.getByRole("main");
  panel.focus();
  panel.blur();
  expect(document.body).toHaveFocus();
  rerender(<Panel view={{ ...view, picks: [...single.picks, { label: "Mapping" }] }} act={send} />);
  expect(screen.getByLabelText("Question")).toHaveFocus();

  // Also restore focus to the editor if Add another stays disabled (canAdd: false) after completing.
  const addAgain = screen.getByRole("button", { name: "Add another" });
  addAgain.focus();
  fireEvent.click(addAgain);
  rerender(<Panel view={{ ...view, canAdd: false }} act={send} />);
  expect(screen.getByLabelText("Question")).toHaveFocus();
});

it("restores focus across send retry and connection recovery transitions when focus drops to body", async () => {
  const send = vi.fn();
  const result = { ...view, picks: [] };
  const { rerender, unmount } = render(<Panel view={{ ...result, phase: "retry" }} act={send} />);
  const retry = screen.getByRole("button", { name: "Try again" });
  expect(retry).toHaveFocus();
  fireEvent.click(retry);
  expect(send).toHaveBeenCalledWith({ kind: "retry" });
  const panel = screen.getByRole("main");
  panel.focus();
  panel.blur();
  expect(document.body).toHaveFocus();
  rerender(<Panel view={{ ...result, phase: "retry", error: "Still offline." }} act={send} />);
  expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
  unmount();

  vi.useFakeTimers();
  let receive!: (event: unknown) => void;
  const invoke = vi.fn()
    .mockResolvedValueOnce(undefined)
    .mockRejectedValueOnce(new Error("disconnected"))
    .mockResolvedValueOnce(undefined);
  vi.stubGlobal("__TAURI_INTERNALS__", {
    invoke,
    unregisterCallback: vi.fn(),
    transformCallback(handler: typeof receive) { receive = handler; return 1; },
  });
  render(<PointChatWindow session="capture-session-recovery" />);
  act(() => receive({ index: 0, message: view }));
  expect(screen.getByLabelText("Question")).toHaveFocus();
  // Trigger a send that fails over the bridge, showing the connection alert.
  fireEvent.change(screen.getByLabelText("Question"), { target: { value: "Why?" } });
  const sendBtn = screen.getByRole("button", { name: "Send" });
  sendBtn.focus();
  await act(async () => { fireEvent.click(sendBtn); });
  const connectRetry = screen.getByRole("button", { name: "Try again" });
  expect(connectRetry).toHaveFocus();
  // Clicking Try again unmounts the alert and should restore focus to the panel editor instead of body.
  fireEvent.click(connectRetry);
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  expect(screen.getByLabelText("Question")).toHaveFocus();
});

it("wraps connection recovery alert and separates Try again and Close inside pc-actions", () => {
  vi.useFakeTimers();
  const invoke = vi.fn();
  const transformCallback = vi.fn().mockReturnValue(1);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke, transformCallback });
  render(<PointChatWindow session="capture-session-alert-layout" />);
  act(() => vi.advanceTimersByTime(5000));
  const alert = screen.getByRole("alert");
  expect(alert).toHaveClass("pc-connect-alert");
  expect(alert).toHaveTextContent("Couldn’t connect to Orbyn.");
  const actions = alert.querySelector(".pc-actions");
  expect(actions).not.toBeNull();
  expect(actions?.contains(screen.getByRole("button", { name: "Try again" }))).toBe(true);
  expect(actions?.contains(screen.getByRole("button", { name: "Close" }))).toBe(true);
});

it("joins selection count and destination notice without a stray separator", () => {
  const { rerender } = render(<Panel view={view} act={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent("2 selections · Local until Send");

  // Two selections with an empty or whitespace notice: no trailing separator.
  rerender(<Panel view={{ ...view, destinations: [{ label: "Billing · Solo", notice: "" }] }} act={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent(/^2 selections$/);

  rerender(<Panel view={{ ...view, destinations: [{ label: "Billing · Solo", notice: "   " }] }} act={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent(/^2 selections$/);

  // Single selection with a notice shows only the notice; without a notice omits the empty status element.
  rerender(<Panel view={{ ...view, picks: [{ label: "CSV export" }] }} act={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent(/^Local until Send$/);

  rerender(<Panel view={{ ...view, picks: [{ label: "CSV export" }], destinations: [{ label: "Billing · Solo", notice: "" }] }} act={vi.fn()} />);
  expect(screen.queryByRole("status")).toBeNull();
});

it("omits the empty question bubble when prompt is cleared or whitespace while preserving the receipt", () => {
  const send = vi.fn();
  const { container, rerender } = render(<Panel view={view} act={send} />);
  fireEvent.change(screen.getByLabelText("Question"), { target: { value: "Temporary prompt" } });

  // Host clears prompt with empty string on receipt.
  rerender(<Panel view={{ ...view, phase: "reply", picks: [], prompt: "", status: "Sent", message: "Delivered to conversation." }} act={send} />);
  expect(container.querySelector(".pc-question")).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent("Sent");
  expect(screen.getByRole("status")).toHaveTextContent("Delivered to conversation.");
  expect(screen.queryByText("Temporary prompt")).toBeNull();

  // Whitespace-only prompt also omits the bubble.
  rerender(<Panel view={{ ...view, phase: "reply", picks: [], prompt: "   \n ", status: "Sent", message: "Delivered to conversation." }} act={send} />);
  expect(container.querySelector(".pc-question")).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent("Sent");

  // Non-empty prompt renders the bubble normally.
  rerender(<Panel view={{ ...view, phase: "reply", picks: [], prompt: "Why?", status: "Sent", message: "Delivered to conversation." }} act={send} />);
  expect(container.querySelector(".pc-question")).toHaveTextContent("Why?");
});

it("UX-289: confirms before discarding unsent work on retry close/Escape and on PointChatWindow IPC failure", async () => {
  const send = vi.fn();
  const { unmount } = render(<Panel view={{ ...view, phase: "retry", prompt: "Why did totals drop?", error: "Delivery unconfirmed." }} act={send} />);
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(send).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Keep" })).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "Keep" }));
  expect(screen.getByText("Why did totals drop?")).toBeVisible();
  expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Discard" }));
  expect(send).toHaveBeenCalledExactlyOnceWith({ kind: "discard" });
  unmount();

  let receive!: (event: unknown) => void;
  const invoke = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("ipc disconnected")).mockResolvedValueOnce(undefined);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke, unregisterCallback: vi.fn(), transformCallback(handler: typeof receive) { receive = handler; return 1; } });
  render(<PointChatWindow session="capture-session-ipc-fail" />);
  act(() => receive({ index: 0, message: view }));
  fireEvent.change(screen.getByLabelText("Question"), { target: { value: "Unsent comment" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Send" })); });
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t connect to Orbyn.");
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("button", { name: "Keep" })).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "Keep" }));
  expect(screen.getByLabelText("Question")).toHaveValue("Unsent comment");
  expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Discard" })); });
  expect(invoke).toHaveBeenLastCalledWith("point_chat_action", { session: "capture-session-ipc-fail", action: { kind: "discard" }, views: undefined });
});

it("UX-284: explains empty selection state, labels Add selection, and retains the draft", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel view={{ ...view, picks: [] }} act={send} />);
  fireEvent.change(screen.getByLabelText("Question"), { target: { value: "Check totals" } });
  expect(screen.getByText("Add a selection to send or add to draft. Your question stays here.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Add selection" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Add another" })).toBeNull();
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Add to draft" })).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(screen.getByLabelText("Question")).toHaveValue("Check totals");
  fireEvent.click(screen.getByRole("button", { name: "Add selection" }));
  expect(send).toHaveBeenCalledExactlyOnceWith({ kind: "add" });
  rerender(<Panel view={{ ...view, picks: [{ label: "CSV export" }] }} act={send} />);
  expect(screen.getByRole("button", { name: "Add another" })).toBeVisible();
  expect(screen.getByLabelText("Question")).toHaveValue("Check totals");
});

it("UX-286: names expiring selections and targets each retake action explicitly", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel view={{ ...view, expiring: true }} act={send} />);
  const multi = screen.getByRole("status");
  expect(multi).toHaveTextContent("All 2 selections expire in 1 minute. Choose one to replace:");
  fireEvent.click(screen.getByRole("button", { name: "Retake Mapping" }));
  expect(send).toHaveBeenLastCalledWith({ kind: "replace", index: 1 });
  rerender(<Panel view={{ ...view, expiring: true }} act={send} />);
  fireEvent.click(screen.getByRole("button", { name: "Retake CSV export" }));
  expect(send).toHaveBeenLastCalledWith({ kind: "replace", index: 0 });
  rerender(<Panel view={{ ...view, picks: [{ label: "CSV export" }], expiring: true }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("CSV export expires in 1 minute.");
  expect(screen.getByRole("button", { name: "Retake CSV export" })).toBeVisible();
  rerender(<Panel view={{ ...view, picks: [], expiring: true }} act={send} />);
  expect(screen.queryByRole("button", { name: /^Retake/ })).toBeNull();
});

it("UX-288: announces visible role=status progress text while send, draft, or host actions are busy", () => {
  const send = vi.fn();
  const { rerender } = render(<Panel view={{ ...view, prompt: "Why?" }} act={send} />);
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByRole("status")).toHaveTextContent("Sending…");
  rerender(<Panel view={{ ...view, prompt: "Why?", busy: true }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Sending…");
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(send).toHaveBeenCalledTimes(1);

  rerender(<Panel view={{ ...view, prompt: "Why?", busy: false }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("2 selections · Local until Send");
  fireEvent.click(screen.getByRole("button", { name: "Add to draft" }));
  expect(screen.getByRole("status")).toHaveTextContent("Adding to draft…");
  rerender(<Panel view={{ ...view, prompt: "Why?", busy: true }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Adding to draft…");

  rerender(<Panel view={{ ...view, prompt: "Why?", busy: false }} act={send} />);
  fireEvent.click(screen.getByLabelText("Mapping"));
  fireEvent.click(screen.getByRole("button", { name: "Remove text" }));
  expect(screen.getByRole("status")).toHaveTextContent("Updating selection…");
  rerender(<Panel view={{ ...view, prompt: "Why?", busy: true }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Updating selection…");

  rerender(<Panel view={{ ...view, prompt: "Why?", busy: false }} act={send} />);
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  rerender(<Panel view={{ ...view, prompt: "Why?", busy: true }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Working…");

  rerender(<Panel view={{ ...view, phase: "retry", picks: [], busy: true, error: "Delivery unconfirmed." }} act={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Working…");
});
