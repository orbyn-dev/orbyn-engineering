import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import type { EngineStatus, Run, Thread } from "../../../api/types";
import { runHandlers } from "../../../product/shell/shortcuts";
import { useUi } from "../../../product/state/ui";
import { Composer } from "./Composer";
import { installComposerTransport, jsonResponse } from "./support/composerTransport";

const run = { id: "r1", state: "running" } as Run;
const thread: Thread = {
  id: "t1", project_id: "p", title: "Thread", engine: "claude", model: "opus", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: run, last_run_state: null, created_at: "", updated_at: "",
};

it("edits a waiting prompt separately from the composer, including by keyboard after cancel", async () => {
  const item = { id: "q1", thread_id: "t1", prompt: "Original", attachment_ids: ["file"], held: false, created_at: "" };
  const transport = installComposerTransport({ threads: { t1: thread }, run, queue: [item] });
  useUi.setState({ drafts: { t1: "Independent draft" } });
  render(<Composer thread={thread} engine={null} showContext />);
  const draft = screen.getByRole("textbox");
  await userEvent.click(await screen.findByRole("button", { name: "Edit: Original" }));
  const editor = screen.getByLabelText("Edit queued message");
  expect(editor).toHaveFocus();
  fireEvent.change(editor, { target: { value: "Discard" } });
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(draft).toHaveValue("Independent draft");
  expect(draft).toHaveFocus();
  expect(transport.requestsFor("PATCH", "/api/queue/q1")).toHaveLength(0);
  act(() => { expect(runHandlers("thread.editQueuedMessage")).toBe(true); });
  const reopened = screen.getByLabelText("Edit queued message");
  expect(reopened).toHaveValue("Original");
  fireEvent.change(reopened, { target: { value: "Revised" } });
  transport.failOnce("PATCH", "/api/queue/q1", 500, "internal", "Save failed");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText(/Save failed/)).toBeVisible();
  expect(reopened).toHaveValue("Revised");
  expect(draft).toHaveValue("Independent draft");
  await waitFor(() => expect(transport.requestsFor("GET", "/api/threads/t1/queue")).toHaveLength(2));
  transport.handleOnce("PATCH", "/api/queue/q1", () => jsonResponse({ ...item, prompt: "Revised" }));
  const refresh = transport.defer("GET", "/api/threads/t1/queue");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText("Revised")).toBeVisible();
  expect(draft).toHaveFocus();
  await act(async () => { refresh.rejectNetwork(); });
  expect(screen.getByRole("button", { name: "Edit: Revised" })).toBeEnabled();
  expect(transport.lastRequest("PATCH", "/api/queue/q1")?.body).toEqual({
    prompt: "Revised",
    expected_prompt: "Original",
  });
  expect(transport.requestsFor("DELETE", "/api/queue/q1")).toHaveLength(0);
  expect(transport.requestsFor("POST", "/api/threads/t1/queue")).toHaveLength(0);
  expect(draft).toHaveValue("Independent draft");
});

it("blocks shortcut steer while editing and disables Edit while shortcut steer is in flight", async () => {
  const steerEngine = {
    id: "claude", name: "Claude", installed: true, detail: null,
    capabilities: { steer: true, resume: true, approval_modes: [] },
  } as unknown as EngineStatus;
  const item = { id: "q1", thread_id: "t1", prompt: "Original prompt", attachment_ids: [], held: false, created_at: "" };
  const transport = installComposerTransport({ threads: { t1: thread }, run, queue: [item] });
  render(<Composer thread={thread} engine={steerEngine} showContext />);

  // While editing, shortcut steer returns false and sends nothing.
  await userEvent.click(await screen.findByRole("button", { name: "Edit: Original prompt" }));
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(false); });
  expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));

  // While shortcut steer is in flight, Edit button and edit shortcut are blocked; 409 on DELETE is ignored cleanly.
  const pendingSteer = transport.defer("POST", "/api/threads/t1/steer");
  transport.failOnce("DELETE", "/api/queue/q1", 409, "stale", "That queued message changed before it could be removed.");
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(true); });
  expect(screen.getByRole("button", { name: "Edit: Original prompt" })).toBeDisabled();
  act(() => { expect(runHandlers("thread.editQueuedMessage")).toBe(false); });
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(false); });

  await act(async () => {
    pendingSteer.resolveJson({ message_id: "m1", state: "delivered" });
  });
  await waitFor(() => expect(transport.requestsFor("DELETE", "/api/queue/q1")).toHaveLength(1));
  expect(transport.lastRequest("DELETE", "/api/queue/q1")?.search).toBe(
    "?expected_prompt_sha256=fc314b5268ff2f218f405b985fadea45b27c6640d725560ff11658ed6e47d799",
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "Edit: Original prompt" })).toBeEnabled());
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});
