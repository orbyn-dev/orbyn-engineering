import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { QueuedMessage } from "../../../api/types";
import { runHandlers } from "../../../product/shell/shortcuts";
import { SESSION_TAB, useUi } from "../../../product/state/ui";
import { QueuedMessages } from "./QueuedMessages";

afterEach(() => vi.restoreAllMocks());

const queued = (id: string, prompt: string, held = false, attachmentIds: string[] = []): QueuedMessage => ({
  id,
  thread_id: "th-crew-1",
  prompt,
  attachment_ids: attachmentIds,
  held,
  created_at: "2026-12-11T00:00:00Z",
});

const WAKE_XML =
  '<crew-bot-results batch_run_id="run-9" count="2" trust="data">\n- Builder (`@build`, `task-1`, status=Done):\n  Fixed bugs.\n</crew-bot-results>';

describe("QueuedMessages", () => {
  it("keeps edits available to copy when dispatch wins and never queues a replacement", async () => {
    const user = userEvent.setup();
    const edit = vi.spyOn(api, "editQueued").mockRejectedValue(new Error("Already dispatched"));
    const props = { threadId: "th-crew-1", running: true, onChange: vi.fn() };
    const view = render(<QueuedMessages {...props} items={[queued("q1", "Original")]} />);
    await user.click(screen.getByRole("button", { name: "Edit: Original" }));
    await user.type(screen.getByLabelText("Edit queued message"), " changes");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(props.onChange).toHaveBeenCalledOnce());
    view.rerender(<QueuedMessages {...props} items={[]} />);
    expect(screen.getByText("This message is no longer queued.")).toBeVisible();
    expect(screen.getByLabelText("Edit queued message")).toHaveValue("Original changes");
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    expect(edit).toHaveBeenCalledOnce();
    expect(edit).toHaveBeenCalledWith("q1", "Original changes", "Original");
    await user.click(screen.getByLabelText("Edit queued message"));
    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("Queued messages")).not.toBeInTheDocument();
  });

  it("shows one status and one resume action for a held queue while retaining each prompt's controls", () => {
    const { container } = render(
      <QueuedMessages
        threadId="th-crew-1"
        running={false}
        items={[queued("q1", "First request", true), queued("q2", "Second request", true)]}
        onChange={vi.fn()}
      />,
    );
    const head = container.querySelector(".queue-head") as HTMLElement;
    expect(within(head).getAllByText(/Queued/)).toHaveLength(1);
    expect(screen.getByText("Queued")).toBeVisible();
    expect(within(head).getByText("2 held")).toBeVisible();
    expect(screen.getByText("Held after the last run stopped.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Resume" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: /Add to the running turn/ })).not.toBeInTheDocument();
    for (const prompt of ["First request", "Second request"]) {
      expect(screen.getByText(prompt)).toBeVisible();
      for (const verb of ["Edit", "Send now", "Remove"]) {
        expect(screen.getByRole("button", { name: `${verb}: ${prompt}` })).toBeEnabled();
      }
    }
  });

  it("holds the prompt's Resume and Send now while its task needs a person, offers Inspect held task recovery, and does not duplicate Queued", async () => {
    const user = userEvent.setup();
    const onInspectHeldTask = vi.fn();
    useUi.setState({ panelTab: null, panelOpen: false });
    const { container, rerender } = render(
      <QueuedMessages
        threadId="th-crew-1"
        running={false}
        heldByTask
        onInspectHeldTask={onInspectHeldTask}
        items={[queued("q1", "Backfill the missing audit rows after the crash.", true)]}
        onChange={vi.fn()}
      />,
    );
    const head = container.querySelector(".queue-head") as HTMLElement;
    expect(within(head).getAllByText(/Queued/)).toHaveLength(1);
    expect(screen.getByText("Queued")).toBeVisible();
    expect(within(head).getByText("1 held")).toBeVisible();
    expect(screen.getByText("Held while the task needs a person. Resume the task first; this queued prompt stays held.")).toBeVisible();
    const inspectBtn = screen.getByRole("button", { name: "Inspect held task" });
    expect(inspectBtn).toBeEnabled();
    await user.click(inspectBtn);
    expect(onInspectHeldTask).toHaveBeenCalledOnce();
    expect(screen.queryByText("Held after the last run stopped.")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Resume" })).not.toBeInTheDocument();
    // No independent send-now either: it would bypass the held task; Edit and Remove remain.
    expect(screen.queryByRole("button", { name: /Send now:/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit: Backfill the missing audit rows after the crash." })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Remove: Backfill the missing audit rows after the crash." })).toBeEnabled();
    expect(screen.getByText("Backfill the missing audit rows after the crash.")).toBeVisible();

    rerender(
      <QueuedMessages
        threadId="th-crew-1"
        running={false}
        heldByTask
        items={[queued("q1", "Backfill the missing audit rows after the crash.", true)]}
        onChange={vi.fn()}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Inspect held task" }));
    expect(useUi.getState().panelTab).toBe(SESSION_TAB);
    expect(useUi.getState().panelOpen).toBe(true);
  });

  it("renders queued crew auto-wake notes calmly without raw XML or user Edit/Steer/Send-now controls", async () => {
    const user = userEvent.setup();
    const removeSpy = vi.spyOn(api, "removeQueued").mockResolvedValue(undefined as never);
    const onChange = vi.fn();

    render(
      <QueuedMessages
        threadId="th-crew-1"
        running
        canSteer
        items={[
          queued("q-wake", WAKE_XML),
          queued("q-human", "Also update the changelog"),
        ]}
        onChange={onChange}
      />,
    );

    const queue = screen.getByLabelText("Queued messages");
    expect(within(queue).getByText("Bot results queued for Chief of Staff")).toBeVisible();
    expect(queue.textContent).not.toContain("<crew-bot-results");
    expect(queue.textContent).not.toContain("batch_run_id");

    // Wake row exposes only a safe Remove button without raw XML in accessible labels.
    const buttons = within(queue).getAllByRole("button");
    for (const button of buttons) {
      expect(button.getAttribute("aria-label") ?? "").not.toContain("<crew-bot-results");
    }
    const removeWake = within(queue).getByRole("button", { name: "Remove queued bot results" });
    await user.click(removeWake);
    expect(removeSpy).toHaveBeenCalledWith("q-wake", WAKE_XML);
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();

    // Human queued message beside it keeps all four normal controls.
    expect(within(queue).getByText("Also update the changelog")).toBeVisible();
    for (const verb of ["Add to the running turn", "Edit", "Send now", "Remove"]) {
      expect(within(queue).getByRole("button", { name: `${verb}: Also update the changelog` })).toBeEnabled();
    }
  });

  it("hides the steer button when canSteer is false even while running", () => {
    render(
      <QueuedMessages
        threadId="t1"
        items={[queued("q1", "check edge cases")]}
        running
        canSteer={false}
        onChange={vi.fn()}
      />,
    );
    expect(screen.queryByRole("button", { name: /^Add to the running turn/ })).toBeNull();
    expect(screen.getByRole("button", { name: /^Send now/ })).toBeInTheDocument();
  });

  it("removes the queued item only when steer is delivered", async () => {
    const steer = vi.spyOn(api, "steer").mockResolvedValue({ message_id: "m1", state: "delivered" });
    const remove = vi.spyOn(api, "removeQueued").mockResolvedValue();
    const onChange = vi.fn();

    render(
      <QueuedMessages
        threadId="t1"
        items={[queued("q1", "check edge cases")]}
        running
        canSteer
        onChange={onChange}
      />,
    );

    await userEvent.click(screen.getByRole("button", { name: /^Add to the running turn/ }));
    await waitFor(() => expect(steer).toHaveBeenCalledWith("t1", "check edge cases", expect.any(String)));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("q1", "check edge cases"));
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("disables Edit while steer is in flight and ignores 409 stale conflict on post-steer delete", async () => {
    let finishSteer!: (value: { message_id: string; state: "delivered" }) => void;
    const steer = vi.spyOn(api, "steer").mockImplementation(
      () => new Promise((resolve) => { finishSteer = resolve; }),
    );
    const remove = vi
      .spyOn(api, "removeQueued")
      .mockRejectedValue(new ApiFailure("stale", "That queued message changed before it could be removed.", 409));
    const onChange = vi.fn();

    render(
      <QueuedMessages
        threadId="t1"
        items={[queued("q1", "check edge cases")]}
        running
        canSteer
        onChange={onChange}
      />,
    );

    await userEvent.click(screen.getByRole("button", { name: /^Add to the running turn/ }));
    expect(steer).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "Edit: check edge cases" })).toBeDisabled();
    expect(screen.getByRole("button", { name: /^Add to the running turn/ })).toBeDisabled();
    act(() => { expect(runHandlers("thread.editQueuedMessage")).toBe(false); });

    finishSteer({ message_id: "m1", state: "delivered" });
    await waitFor(() => expect(remove).toHaveBeenCalledWith("q1", "check edge cases"));
    await waitFor(() => expect(onChange).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit: check edge cases" })).toBeEnabled();
  });

  it("keeps unsaved text editable with the conflict error when editQueued returns 409", async () => {
    const user = userEvent.setup();
    const edit = vi
      .spyOn(api, "editQueued")
      .mockRejectedValue(new ApiFailure("stale", "That queued message changed in another window. Reload before saving.", 409));
    const onChange = vi.fn();

    render(
      <QueuedMessages
        threadId="t1"
        items={[queued("q1", "Original")]}
        running
        onChange={onChange}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Edit: Original" }));
    const editor = screen.getByLabelText("Edit queued message");
    await user.type(editor, " unsaved");
    await user.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText(/changed in another window/i)).toBeVisible();
    expect(editor).toHaveValue("Original unsaved");
    expect(editor).not.toHaveAttribute("readonly");
    expect(edit).toHaveBeenCalledWith("q1", "Original unsaved", "Original");
    expect(onChange).toHaveBeenCalledOnce();
  });

  it("guards removal of an attached row against another window's edit", async () => {
    const remove = vi.spyOn(api, "removeQueued")
      .mockRejectedValue(new ApiFailure("stale", "Queued message changed.", 409));
    const onChange = vi.fn();
    const queue = (prompt: string) => (
      <QueuedMessages threadId="t1" running canSteer items={[queued("q1", prompt, false, ["file"])]} onChange={onChange} />
    );
    const view = render(queue("Read file"));
    expect(screen.queryByRole("button", { name: /^Add to the running turn/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Remove: Read file" }));
    expect(remove).toHaveBeenCalledWith("q1", "Read file");
    expect(await screen.findByText("Queued message changed.")).toBeVisible();
    expect(onChange).toHaveBeenCalledOnce();
    view.rerender(queue("Read updated file"));
    expect(screen.getByRole("alert")).toHaveTextContent("Queued message changed.");
    expect(remove).toHaveBeenCalledOnce();
    remove.mockResolvedValueOnce();
    await userEvent.click(screen.getByRole("button", { name: "Remove: Read updated file" }));
    expect(remove).toHaveBeenLastCalledWith("q1", "Read updated file");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([409, 500])("refreshes a failed crew removal only on conflict (%i)", async (status) => {
    vi.spyOn(api, "removeQueued").mockRejectedValue(new ApiFailure(status === 409 ? "stale" : "internal", "Removal failed.", status));
    const onChange = vi.fn();
    render(<QueuedMessages threadId="t1" running items={[queued("q1", WAKE_XML)]} onChange={onChange} />);
    await userEvent.click(screen.getByRole("button", { name: "Remove queued bot results" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Removal failed.");
    expect(onChange).toHaveBeenCalledTimes(status === 409 ? 1 : 0);
  });

  it("removes the newly enqueued duplicate and preserves the original row when steer falls back to queued", async () => {
    const steer = vi
      .spyOn(api, "steer")
      .mockResolvedValue({ message_id: "m2", state: "queued", queued_message_id: "new-dup-id" });
    const remove = vi.spyOn(api, "removeQueued").mockResolvedValue();
    const onChange = vi.fn();

    render(
      <QueuedMessages
        threadId="t1"
        items={[queued("q1", "check edge cases")]}
        running
        canSteer
        onChange={onChange}
      />,
    );

    await userEvent.click(screen.getByRole("button", { name: /^Add to the running turn/ }));
    await waitFor(() => expect(steer).toHaveBeenCalledWith("t1", "check edge cases", expect.any(String)));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("new-dup-id", "check edge cases"));
    expect(remove).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(onChange).toHaveBeenCalledTimes(1));
  });

  it("shows a compact queue count badge and disables Move up / Move down at the top and bottom bounds", () => {
    render(
      <QueuedMessages
        threadId="t1"
        running
        items={[queued("q1", "First item"), queued("q2", "Second item"), queued("q3", "Third item")]}
        onChange={vi.fn()}
      />,
    );
    expect(screen.getByText("Queued · 3")).toBeVisible();
    expect(screen.getByRole("button", { name: "Move up: First item" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move down: First item" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Move up: Second item" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Move down: Second item" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Move up: Third item" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Move down: Third item" })).toBeDisabled();
    expect(document.querySelector("select")).toBeNull();
  });

  it("reorders items via keyboard buttons while preserving focus and attachments", async () => {
    const user = userEvent.setup();
    const initial = [queued("q1", "First"), queued("q2", "Second"), queued("q3", "Third with file", false, ["att-1"])];
    const reorder = vi
      .spyOn(api, "reorderQueue")
      .mockResolvedValueOnce([initial[0]!, initial[2]!, initial[1]!])
      .mockResolvedValueOnce([initial[2]!, initial[0]!, initial[1]!]);
    function Harness() {
      const [items, setItems] = useState(initial);
      return <QueuedMessages threadId="t1" running canSteer items={items} onChange={vi.fn()} onReordered={setItems} />;
    }

    render(<Harness />);
    screen.getByRole("button", { name: "Move up: Third with file" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(reorder).toHaveBeenNthCalledWith(1, "t1", "q3", "q2", ["q1", "q2", "q3"]));
    await waitFor(() => expect(screen.getAllByRole("listitem").map((row) => row.textContent)).toEqual(["First", "Third with file", "Second"]));
    expect(screen.getByRole("button", { name: "Move up: Third with file" })).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Add to the running turn: Third with file" })).not.toBeInTheDocument();

    await user.keyboard("{Enter}");
    await waitFor(() => expect(reorder).toHaveBeenNthCalledWith(2, "t1", "q3", "q1", ["q1", "q3", "q2"]));
    await waitFor(() => expect(screen.getAllByRole("listitem").map((row) => row.textContent)).toEqual(["Third with file", "First", "Second"]));
    expect(screen.getByRole("button", { name: "Move up: Third with file" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move down: Third with file" })).toHaveFocus();
  });

  it("reorders items via pointer drag-and-drop with expected snapshot IDs", async () => {
    const initial = [queued("q1", "Alpha"), queued("q2", "Beta"), queued("q3", "Gamma")];
    const reorder = vi
      .spyOn(api, "reorderQueue")
      .mockResolvedValueOnce([initial[0]!, initial[2]!, initial[1]!])
      .mockResolvedValueOnce([initial[2]!, initial[1]!, initial[0]!]);
    function Harness() {
      const [items, setItems] = useState(initial);
      return <QueuedMessages threadId="t1" running items={items} onChange={vi.fn()} onReordered={setItems} />;
    }

    render(<Harness />);
    const dataTransfer = { effectAllowed: "none", dropEffect: "none", setData: vi.fn(), getData: vi.fn(() => "q3") };
    const rows = screen.getAllByRole("listitem");
    fireEvent.dragStart(rows[2]!, { dataTransfer });
    fireEvent.dragOver(rows[1]!, { dataTransfer });
    expect(rows[1]!).toHaveAttribute("data-drop-target", "true");
    fireEvent(rows[1]!, new MouseEvent("dragleave", { bubbles: true, relatedTarget: within(rows[1]!).getByText("Beta") }));
    expect(rows[1]!).toHaveAttribute("data-drop-target", "true");
    fireEvent.drop(rows[1]!, { dataTransfer });
    await waitFor(() => expect(reorder).toHaveBeenNthCalledWith(1, "t1", "q3", "q2", ["q1", "q2", "q3"]));
    await waitFor(() => expect(screen.getAllByRole("listitem").map((row) => row.textContent)).toEqual(["Alpha", "Gamma", "Beta"]));

    dataTransfer.getData.mockReturnValue("q1");
    const nextRows = screen.getAllByRole("listitem");
    fireEvent.dragStart(nextRows[0]!, { dataTransfer });
    fireEvent.dragOver(nextRows[2]!, { dataTransfer });
    fireEvent.drop(nextRows[2]!, { dataTransfer });
    await waitFor(() => expect(reorder).toHaveBeenNthCalledWith(2, "t1", "q1", null, ["q1", "q3", "q2"]));
  });

  it("shows an inline 409 stale-snapshot notice, focuses Refresh order, and recovers cleanly", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "reorderQueue")
      .mockRejectedValueOnce(new ApiFailure("stale", "The queue changed. Refresh it and try again.", 409))
      .mockRejectedValueOnce(new ApiFailure("stale", "Only waiting prompts can move. Held, priority and Crew items stay in place.", 409));
    const onChange = vi.fn();
    const view = render(<QueuedMessages threadId="t1" running items={[queued("q1", "First"), queued("q2", "Second")]} onChange={onChange} />);

    await user.click(screen.getByRole("button", { name: "Move up: Second" }));
    const notice = await screen.findByRole("status");
    expect(notice).toHaveAttribute("data-queue-stale", "409");
    expect(within(notice).getByText("The queue changed. Refresh it and try again.")).toBeVisible();
    const refreshBtn = within(notice).getByRole("button", { name: "Refresh order" });
    expect(refreshBtn).toHaveFocus();
    expect(onChange).not.toHaveBeenCalled();

    await user.click(refreshBtn);
    expect(onChange).toHaveBeenCalledOnce();
    view.rerender(<QueuedMessages threadId="t1" running items={[queued("q2", "Second"), queued("q3", "Third")]} onChange={onChange} />);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(screen.getByText("Queued · 2")).toBeVisible();

    // Protected-row 409 renders backend message directly without mislabeling.
    await user.click(screen.getByRole("button", { name: "Move up: Third" }));
    const protectedNotice = await screen.findByRole("status");
    expect(protectedNotice.textContent).not.toContain("Queue order changed.");
    expect(within(protectedNotice).getByText(/Only waiting prompts can move/i)).toBeVisible();
  });

  it("locks crew-wake Remove and held Resume during reorder and restores focus on non-409 failure", async () => {
    const user = userEvent.setup();
    let rejectReorder!: (err: unknown) => void;
    vi.spyOn(api, "reorderQueue").mockImplementation(() => new Promise((_, rej) => { rejectReorder = rej; }));
    render(
      <QueuedMessages
        threadId="t1"
        running
        items={[queued("q-held", "Held item", true), queued("q-wake", WAKE_XML), queued("q1", "First"), queued("q2", "Second")]}
        onChange={vi.fn()}
      />,
    );
    expect(screen.queryByRole("button", { name: /Move up: Held item/ })).not.toBeInTheDocument();
    const moveUp = screen.getByRole("button", { name: "Move up: Second" });
    moveUp.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Remove queued bot results" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Resume" })).toBeDisabled();
    await act(async () => { rejectReorder(new ApiFailure("internal", "Service unavailable", 500)); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Service unavailable");
    expect(moveUp).toHaveFocus();
  });

  it("restores focus to neighbor row or composer when a focused queued message is removed", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "removeQueued").mockResolvedValue(undefined as never);
    const items = [queued("q1", "First"), queued("q2", "Second")];
    const view = render(<div className="composer-stack"><QueuedMessages threadId="t1" running items={items} onChange={vi.fn()} /><textarea aria-label="Message" /></div>);
    const removeFirst = screen.getByRole("button", { name: "Remove: First" });
    removeFirst.focus();
    await user.click(removeFirst);
    view.rerender(<div className="composer-stack"><QueuedMessages threadId="t1" running items={[items[1]!]} onChange={vi.fn()} /><textarea aria-label="Message" /></div>);
    expect(document.activeElement).not.toBe(document.body);
    const removeSecond = screen.getByRole("button", { name: "Remove: Second" });
    removeSecond.focus();
    await user.click(removeSecond);
    view.rerender(<div className="composer-stack"><QueuedMessages threadId="t1" running items={[]} onChange={vi.fn()} /><textarea aria-label="Message" /></div>);
    expect(screen.getByLabelText("Message")).toHaveFocus();
  });
});
