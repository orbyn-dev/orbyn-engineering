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

const steerEngine = {
  id: "claude", name: "Claude", installed: true, detail: null,
  capabilities: { steer: true, resume: true, approval_modes: [] },
} as unknown as EngineStatus;

it("keeps attached prompts queued and never steers a later message by shortcut", async () => {
  const first = { id: "q1", thread_id: "t1", prompt: "Read files", attachment_ids: ["file-a", "file-b"], held: false, created_at: "" };
  const transport = installComposerTransport({
    threads: { t1: thread }, run,
    queue: [first, { ...first, id: "q2", prompt: "Later", attachment_ids: [] }],
  });
  // The row can render before useCommand publishes the new queue to the shortcut.
  // Resolve each load inside act so both the blocked and accepted dispatch see that queue.
  const mountQueue = async () => {
    const load = transport.defer("GET", "/api/threads/t1/queue");
    const view = render(<Composer thread={thread} engine={steerEngine} showContext />);
    await act(async () => { load.resolveJson(transport.queue); });
    expect(screen.getByRole("button", { name: "Add to the running turn: Later" })).toBeEnabled();
    return view;
  };
  const view = await mountQueue();
  expect(screen.queryByRole("button", { name: "Add to the running turn: Read files" })).toBeNull();
  expect(screen.getByRole("button", { name: "Send now: Read files" })).toBeEnabled();
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(false); });
  expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(0);
  expect(transport.requestsFor("DELETE", "/api/queue/q1")).toHaveLength(0);
  expect(transport.requestsFor("DELETE", "/api/queue/q2")).toHaveLength(0);

  // Once the attached row leaves the queue, the same command works for the next text prompt.
  view.unmount();
  transport.queue.shift();
  await mountQueue();
  const pendingSteer = transport.defer("POST", "/api/threads/t1/steer");
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(true); });
  await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(1));
  expect(transport.lastRequest("POST", "/api/threads/t1/steer")?.body).toMatchObject({ prompt: "Later" });
  expect(transport.requestsFor("DELETE", "/api/queue/q2")).toHaveLength(0);

  await act(async () => { pendingSteer.resolveJson({ message_id: "m1", state: "delivered" }); });
  await waitFor(() => expect(transport.requestsFor("DELETE", "/api/queue/q2")).toHaveLength(1));
  expect(transport.requestsFor("DELETE", "/api/queue/q1")).toHaveLength(0);
  expect(transport.lastRequest("DELETE", "/api/queue/q2")?.search).toBe("?expected_prompt_sha256=73b6e48a1b552d112502d37a7b7870436efc5ea1de0bca58ccf12d6ae15d3a0c");
});

it.each([
  { state: "delivered", removeId: "q1", queued_message_id: undefined },
  { state: "queued", removeId: "fallback", queued_message_id: "fallback" },
])("guards delayed $state shortcut cleanup and blocks concurrent edits", async ({ state, removeId, queued_message_id }) => {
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
  transport.failOnce("DELETE", `/api/queue/${removeId}`, 409, "stale", "That queued message changed before it could be removed.");
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(true); });
  expect(screen.getByRole("button", { name: "Edit: Original prompt" })).toBeDisabled();
  act(() => { expect(runHandlers("thread.editQueuedMessage")).toBe(false); });
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(false); });

  await act(async () => {
    pendingSteer.resolveJson({ message_id: "m1", state, queued_message_id });
  });
  await waitFor(() => expect(transport.requestsFor("DELETE", `/api/queue/${removeId}`)).toHaveLength(1));
  expect(transport.lastRequest("DELETE", `/api/queue/${removeId}`)?.search).toBe(
    "?expected_prompt_sha256=fc314b5268ff2f218f405b985fadea45b27c6640d725560ff11658ed6e47d799",
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "Edit: Original prompt" })).toBeEnabled());
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("reorders queued prompts, blocks steer shortcut while reordering, and recovers from 409 without losing draft or run", async () => {
  const user = userEvent.setup();
  const q1 = { id: "q1", thread_id: "t1", prompt: "First follow-up", attachment_ids: [], held: false, created_at: "" };
  const q2 = { id: "q2", thread_id: "t1", prompt: "Second follow-up", attachment_ids: ["a1"], held: false, created_at: "" };
  const q3 = { id: "q3", thread_id: "t1", prompt: "Third follow-up", attachment_ids: [], held: false, created_at: "" };
  const transport = installComposerTransport({ threads: { t1: thread }, run, queue: [q1, q2, q3] });
  useUi.setState({ drafts: { t1: "Draft stays safe" } });
  render(<Composer thread={thread} engine={steerEngine} showContext />);

  expect(await screen.findByText("Queued · 3")).toBeVisible();
  const draft = screen.getByRole("textbox");

  // While reorder is in flight, thread.steerQueuedMessage must be blocked.
  const pendingReorder = transport.defer("POST", "/api/threads/t1/queue/reorder");
  screen.getByRole("button", { name: "Move up: Third follow-up" }).focus();
  await user.keyboard("{Enter}");
  act(() => { expect(runHandlers("thread.steerQueuedMessage")).toBe(false); });
  expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(0);
  await act(async () => { pendingReorder.resolveJson([q1, q3, q2]); });
  transport.queue = [q1, q3, q2];
  expect(transport.lastRequest("POST", "/api/threads/t1/queue/reorder")?.body).toEqual({
    id: "q3", before_id: "q2", expected_ids: ["q1", "q2", "q3"],
  });
  await waitFor(() =>
    expect(screen.getAllByRole("listitem").map((row) => row.textContent)).toEqual(["First follow-up", "Third follow-up", "Second follow-up"]),
  );
  expect(screen.getByRole("button", { name: "Move up: Third follow-up" })).toHaveFocus();
  expect(draft).toHaveValue("Draft stays safe");

  // Simulate another window/turn dequeuing q1 so our next reorder hits 409 stale snapshot.
  transport.queue = [q3, q2];
  await user.click(screen.getByRole("button", { name: "Move up: Second follow-up" }));
  expect(await screen.findByText(/The queue changed/i)).toBeVisible();
  expect(draft).toHaveValue("Draft stays safe");
  expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(0);

  // Refresh order re-syncs queue state cleanly without losing draft or interrupting the run.
  await user.click(screen.getByRole("button", { name: "Refresh order" }));
  await waitFor(() => expect(screen.getByText("Queued · 2")).toBeVisible());
  expect(screen.getAllByRole("listitem").map((row) => row.textContent)).toEqual(["Third follow-up", "Second follow-up"]);
  expect(screen.queryByText(/The queue changed/i)).not.toBeInTheDocument();
  expect(draft).toHaveValue("Draft stays safe");
  expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(0);
});
