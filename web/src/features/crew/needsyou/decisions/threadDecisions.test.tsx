import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import type { Thread } from "../../../../generated/Thread";
import type { Approval } from "../../../../generated/Approval";
import { useWorkspace } from "../../../../product/state/workspace";
import { threadDecisions } from "./threadDecisions";
import { PausedThreads } from "./PausedThreads";

const chat = { id: "t", project_id: "a", title: "Task", active_run: { id: "r", state: "awaiting_approval" } } as Thread;
it("opens the original chat for an active request and ignores past approvals", () => {
  const pending = { id: "a", thread_id: "t", run_id: "r", state: "pending", summary: "Write a file" } as Approval;
  expect(threadDecisions({ t: chat }, [pending, { ...pending, id: "b", state: "expired" }])).toMatchObject([
    { id: "chat-approval:a", thread: "t", project: "a", actions: [{ key: "open-thread" }] },
  ]);
  expect(threadDecisions({ t: chat }, [])).toMatchObject([{ id: "chat-input:r", kind: "questions" }]);
});

it.each(["crew", "subagent", "side"])("opens %s input requests on the parent chat", (relation) => {
  const worker = { ...chat, lifecycle: { relation, parent_thread_id: "parent" } } as Thread;
  expect(threadDecisions({ t: worker }, [])).toMatchObject([{ thread: "parent" }]);
});

it("separates a reset from a future pause and never counts either as a decision", () => {
  const paused = (id: string, at: number) => ({ ...chat, id, title: id, active_run: null,
    lifecycle: { limit: { resets_at: new Date(at).toISOString() } } }) as unknown as Thread;
  const threads = { later: paused("later", Date.now() + 60_000), past: paused("past", Date.now() - 5000) };
  expect(threadDecisions(threads, [])).toEqual([]);
  useWorkspace.setState({ threads });
  const view = render(<PausedThreads project="b" />);
  expect(screen.queryByText("Paused")).toBeNull();
  view.rerender(<PausedThreads project={null} />);
  expect(screen.getByText("Ready to retry")).toBeVisible();
  expect(screen.getByText(/Rate limited until/)).toBeVisible();
  expect(screen.getAllByText("Resume")).toHaveLength(1);
});
