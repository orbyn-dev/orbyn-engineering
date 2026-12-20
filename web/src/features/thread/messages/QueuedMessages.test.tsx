import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { QueuedMessage } from "../../../api/types";
import { runHandlers } from "../../../product/shell/shortcuts";
import { QueuedMessages } from "./QueuedMessages";

afterEach(() => vi.restoreAllMocks());

const queued = (id: string, prompt: string, held = false): QueuedMessage => ({
  id,
  thread_id: "th-crew-1",
  prompt,
  attachment_ids: [],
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
    render(
      <QueuedMessages
        threadId="th-crew-1"
        running={false}
        items={[queued("q1", "First request", true), queued("q2", "Second request", true)]}
        onChange={vi.fn()}
      />,
    );
    expect(screen.getByText("Queued")).toBeVisible();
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

  it("holds the prompt's Resume and Send now while its task needs a person, with honest guidance", () => {
    render(
      <QueuedMessages
        threadId="th-crew-1"
        running={false}
        heldByTask
        items={[queued("q1", "Backfill the missing audit rows after the crash.", true)]}
        onChange={vi.fn()}
      />,
    );
    expect(screen.getByText("Queued")).toBeVisible();
    expect(screen.getByText("Held while the task needs a person. Resume the task first; this queued prompt stays held.")).toBeVisible();
    expect(screen.queryByText("Held after the last run stopped.")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Resume" })).not.toBeInTheDocument();
    // No independent send-now either: it would bypass the held task; Edit and Remove remain.
    expect(screen.queryByRole("button", { name: /Send now:/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit: Backfill the missing audit rows after the crash." })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Remove: Backfill the missing audit rows after the crash." })).toBeEnabled();
    expect(screen.getByText("Backfill the missing audit rows after the crash.")).toBeVisible();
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
    expect(removeSpy).toHaveBeenCalledWith("q-wake");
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
    await waitFor(() => expect(remove).toHaveBeenCalledWith("new-dup-id"));
    expect(remove).not.toHaveBeenCalledWith("q1");
    await waitFor(() => expect(onChange).toHaveBeenCalledTimes(1));
  });
});
