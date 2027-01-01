import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../api/client";
import type { QueuedMessage, Run, Thread } from "../../api/types";
import { LimitBanner } from "./banners/ThreadBanners";
import { TimelineRow } from "./timeline/items";
import type { StoppedItem, ThreadItem } from "../../product/timeline/types";
import { emptyLog } from "../../product/timeline/projection";
import { ArchivedBanner, CompactingStep, useThreadChip } from "./ThreadStates";
import { GoalLine, inspectGoalQueue, parseQueuedGoalCommand } from "./view/ThreadStatusLines";
import { useCompacting } from "./useCompacting";
import { useThreadLogs } from "../../product/state/threadLogs";

const thread: Thread = { id: "t", project_id: "p", title: "T", engine: "codex", model: null,
  cwd: "/fixture", worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: "completed", created_at: "", updated_at: "",
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised" } };
const running: Run = { id: "r1", thread_id: "t", state: "running", error: null, started_at: "", ended_at: null };
const user = (text: string): ThreadItem => ({ kind: "message", key: "u", seq: 1, runId: "r1", ts: "", role: "user", text, done: true });
const load = (items: ThreadItem[]) => useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, items } } }));

beforeEach(() => useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} }));
afterEach(() => { vi.restoreAllMocks(); vi.useRealTimers(); });

it("x-chat-interrupted: marks where a run was stopped, with the time, and keeps it in view", () => {
  const notice: ThreadItem = { kind: "notice", key: "n", seq: 2, runId: "r1", ts: "2026-11-08T14:02:00Z", tone: "neutral", text: "Stopped", code: "run_stopped" };
  render(<TimelineRow entry={notice} live={false} tools={[]} />);
  expect(screen.getByText(/Stopped/)).toHaveTextContent(/^Stopped · /);
});

it("x-chat-compacting: shows the compact step while a compact run is going, and not for any other run", () => {
  load([user("/compact")]);
  const view = render(<CompactingStep thread={{ ...thread, active_run: running }} />);
  expect(screen.getByRole("status")).toHaveTextContent("Compacting");
  view.unmount();
  load([user("hello")]);
  render(<CompactingStep thread={{ ...thread, active_run: running }} />);
  expect(screen.queryByRole("status")).toBeNull();
});

it("x-chat-compacting: says the size the compact started from without extra note text", () => {
  load([user("/compact")]);
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, items: [user("/compact")], usage: { total_tokens: 184_000, context_window: 200_000 } } } }));
  render(<CompactingStep thread={{ ...thread, active_run: running }} />);
  const step = screen.getByRole("status");
  expect(step).toHaveTextContent("Compacting · 184k tokens");
  expect(step.querySelector(".compacting-note")).toBeNull();
  expect(step.querySelector(".spin")).not.toBeNull();
});

it("x-chat-archived: offers Fork to new thread beside Unarchive once the thread has a run to fork from", () => {
  load([user("Find out why login sends people back to /home.")]);
  render(<ArchivedBanner thread={thread} />);
  expect(screen.getByRole("status")).toHaveTextContent("This thread is archived and read-only.");
  expect(screen.getByRole("button", { name: "Fork to new thread" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Unarchive" })).toBeEnabled();
});

it("tells the composer to wait only while compacting", () => {
  load([user("/compact")]);
  const seen: boolean[] = [];
  function Probe({ value }: { value: Thread }) {
    seen.push(useCompacting(value));
    return null;
  }
  render(<Probe value={{ ...thread, active_run: running }} />);
  render(<Probe value={thread} />);
  expect(seen).toEqual([true, false]);
});

it("x-chat-archived: says an archived thread is read-only, with Unarchive, and not unarchivable until its folder is back", () => {
  const view = render(<ArchivedBanner thread={thread} />);
  expect(screen.getByText("This thread is archived and read-only.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Unarchive" })).toBeEnabled();
  view.unmount();
  render(<ArchivedBanner thread={{ ...thread, project_removed: true }} />);
  expect(screen.getByRole("button", { name: "Unarchive" })).toBeDisabled();
});

it("x-chat-ratelimit: counts down a rate limit outside the live region, and ends the wait at zero", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-11-08T14:00:00Z"));
  const limited = { ...thread, lifecycle: { ...thread.lifecycle!, limit: { message: "Usage limit reached.", stopped_at: "2026-11-08T13:58:00Z", resets_at: "2026-11-08T14:02:14Z", resume_at: null } } };
  render(<LimitBanner thread={limited} />);
  const group = screen.getByRole("group", { name: "Limited" });
  expect(group).toHaveTextContent("Usage limit reached");
  expect(group).toHaveTextContent("Try again in 2m 14s");
  // The live region never holds the ticking text.
  expect(screen.getByRole("status")).not.toHaveTextContent(/\d+m \d+s/);
  expect(screen.getByRole("button", { name: "Resume at reset" })).toBeInTheDocument();
  act(() => vi.advanceTimersByTime(60_000));
  expect(group).toHaveTextContent("Try again in 1m 14s");
  act(() => vi.advanceTimersByTime(75_000));
  expect(group).not.toHaveTextContent("Try again in");
  expect(screen.getByRole("status")).toHaveTextContent("The wait is over.");
  expect(screen.queryByRole("button", { name: "Resume at reset" })).toBeNull();
  expect(screen.queryByRole("button", { name: /Snooze until reset/ })).toBeNull();
  expect(screen.getByRole("button", { name: "Resume" })).toBeInTheDocument();
});

function Chip({ value }: { value: Thread }) {
  return <>{useThreadChip(value)}</>;
}

it("says in the header when a thread is archived, compacting or waiting out a limit", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-11-08T14:00:00Z"));
  const archived = render(<Chip value={{ ...thread, lifecycle: { ...thread.lifecycle!, archived_at: "2026-11-03T09:00:00Z" } }} />);
  expect(archived.container).toHaveTextContent(/^Archived 3 Nov$/);
  archived.unmount();
  load([user("/compact")]);
  const compacting = render(<Chip value={{ ...thread, active_run: running }} />);
  expect(compacting.container).toHaveTextContent("Compacting");
  compacting.unmount();
  const limited = { ...thread, lifecycle: { ...thread.lifecycle!, limit: { message: "x", stopped_at: "2026-11-08T13:58:00Z", resets_at: "2026-11-08T14:02:14Z", resume_at: null } } };
  const waiting = render(<Chip value={limited} />);
  expect(waiting.container).toHaveTextContent("Waiting · 2m 14s");
  waiting.unmount();
  expect(render(<Chip value={thread} />).container).toBeEmptyDOMElement();
});

it("thread-background-stopped: labels a stopped Claude or Codex subagent Subagent, a shell Shell and anything else Background task", () => {
  const item: ThreadItem = { kind: "stopped", key: "stopped:r1", seq: 3, runId: "r1", ts: "", tasks: [
    { taskId: "a", taskType: "local_agent", description: "Review callers" },
    { taskId: "c", taskType: "codex_subagent", description: "Reviewer" },
    { taskId: "s", taskType: "local_bash", description: "pnpm dev" },
    { taskId: "m", taskType: "monitor", description: null },
  ] };
  const { container } = render(<TimelineRow entry={item} live={false} tools={[]} />);
  expect(screen.getByText("Stopped when the run ended")).toBeVisible();
  const kinds = [...container.querySelectorAll(".stopped-kind")].map((el) => el.textContent);
  expect(kinds).toEqual(["Subagent", "Subagent", "Shell", "Background task"]);
  expect(within(screen.getByRole("region", { name: "Stopped when the run ended" })).queryAllByRole("button")).toHaveLength(0);
});

const stoppedItem = (tasks: StoppedItem["tasks"]): StoppedItem => ({
  kind: "stopped", key: "stopped:r1", seq: 3, runId: "r1", ts: "", tasks,
});
const stoppedRows = () =>
  [...screen.getByRole("region", { name: "Stopped when the run ended" }).querySelectorAll(".stopped-row")].map((row) => row.textContent);

it("thread-background-stopped-narrow: says Stopped when the run ended with one Type · description row for a shell and a subagent, and nothing to press; the long description is kept whole", () => {
  const long = "Review every caller of after() in the auth module for open redirects and report any that pass the next parameter through unchecked";
  render(
    <TimelineRow
      entry={stoppedItem([
        { taskId: "s", taskType: "local_bash", description: "pnpm dev --port 5173" },
        { taskId: "a", taskType: "local_agent", description: long },
      ])}
      live={false}
      tools={[]}
    />,
  );
  expect(screen.getByText("Stopped when the run ended")).toBeVisible();
  expect(stoppedRows()).toEqual(["Shell · pnpm dev --port 5173", `Subagent · ${long}`]);
  expect(within(screen.getByRole("region", { name: "Stopped when the run ended" })).queryAllByRole("button")).toHaveLength(0);
});

it("thread-background-stopped-many, thread-background-stopped-many-narrow: lists five tasks one row each in the order the engine reported them, with no grouping or count, and a task with no description shows its type alone", () => {
  render(
    <TimelineRow
      entry={stoppedItem([
        { taskId: "a1", taskType: "local_agent", description: "Review callers of after()" },
        { taskId: "a2", taskType: "local_agent", description: "Check the login tests for stale redirects" },
        { taskId: "s1", taskType: "local_bash", description: "pnpm dev --port 5173" },
        { taskId: "s2", taskType: "local_bash", description: "pnpm typecheck --watch" },
        { taskId: "m1", taskType: "monitor", description: null },
      ])}
      live={false}
      tools={[]}
    />,
  );
  expect(stoppedRows()).toEqual([
    "Subagent · Review callers of after()",
    "Subagent · Check the login tests for stale redirects",
    "Shell · pnpm dev --port 5173",
    "Shell · pnpm typecheck --watch",
    "Background task",
  ]);
  expect(screen.getAllByText("Stopped when the run ended")).toHaveLength(1);
});

it("detects compaction via local prompts, /compact with instructions, running activities, and settles on context.compacted", () => {
  const seen: boolean[] = [];
  function Probe({ value }: { value: Thread }) {
    seen.push(useCompacting(value));
    return null;
  }

  // Local prompt before log echoes user message
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items: [{ ...user("earlier"), runId: "r0" }] } }, prompts: { t: [{ runId: "r1", text: "/compact" }] } });
  const first = render(<Probe value={{ ...thread, active_run: running }} />);
  first.unmount();

  // Cross-run isolation: an older /compact run must not mark a newer active run as compacting
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items: [{ ...user("/compact"), runId: "r0" }] } }, prompts: {} });
  const crossRun = render(<Probe value={{ ...thread, active_run: running }} />);
  crossRun.unmount();

  // /compact with instructions
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items: [user("/compact focus on auth")] } }, prompts: {} });
  const second = render(<Probe value={{ ...thread, active_run: running }} />);
  second.unmount();

  // Settles once context.compacted arrives after the prompt
  const compactedNotice: ThreadItem = {
    kind: "notice",
    key: "n-compact",
    seq: 2,
    runId: "r1",
    ts: "",
    tone: "neutral",
    text: "Conversation compacted",
    code: "context.compacted",
  };
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items: [user("/compact"), compactedNotice] } }, prompts: {} });
  const third = render(<Probe value={{ ...thread, active_run: running }} />);
  third.unmount();

  // Active context-compaction activity even without active_run
  const runningActivity: ThreadItem = {
    kind: "activity",
    key: "act-cmp",
    seq: 3,
    runId: "r1",
    ts: "",
    activityType: "context-compaction",
    content: { status: "running" },
  };
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items: [runningActivity] } }, prompts: {} });
  const fourth = render(<Probe value={thread} />);
  fourth.unmount();

  expect(seen).toEqual([true, false, true, false, true]);
});

it("renders context.compacted notices and context-compaction activities as horizontal dividers", () => {
  const compacted: ThreadItem = {
    kind: "notice",
    key: "n-c",
    seq: 1,
    runId: "r1",
    ts: "",
    tone: "neutral",
    text: "Conversation compacted · 180,000 → 40,000 tokens",
    code: "context.compacted",
  };
  const view1 = render(<TimelineRow entry={compacted} live={false} tools={[]} />);
  expect(screen.getByRole("separator", { name: "Conversation compacted · 180,000 → 40,000 tokens" })).toBeVisible();
  view1.unmount();

  const runningAct: ThreadItem = {
    kind: "activity",
    key: "a-run",
    seq: 2,
    runId: "r1",
    ts: "",
    activityType: "context-compaction",
    content: { status: "running" },
  };
  const view2 = render(<TimelineRow entry={runningAct} live={true} tools={[]} />);
  const runningSep = screen.getByRole("separator", { name: "Compacting conversation…" });
  expect(runningSep).toBeVisible();
  expect(runningSep.querySelector(".spin")).not.toBeNull();
  view2.unmount();

  for (const status of ["stopped", "cancelled", "canceled"]) {
    const stoppedAct: ThreadItem = {
      kind: "activity",
      key: `a-${status}`,
      seq: 3,
      runId: "r1",
      ts: "",
      activityType: "context-compaction",
      content: { status },
    };
    const stoppedView = render(<TimelineRow entry={stoppedAct} live={false} tools={[]} />);
    expect(screen.getByRole("separator", { name: "Compaction stopped" })).toBeVisible();
    stoppedView.unmount();
  }

  const failedAct: ThreadItem = {
    kind: "activity",
    key: "a-fail",
    seq: 4,
    runId: "r1",
    ts: "",
    activityType: "context-compaction",
    content: { status: "failed", error: "Context limit" },
  };
  render(<TimelineRow entry={failedAct} live={false} tools={[]} />);
  const sep = screen.getByRole("separator", { name: "Compaction failed · Context limit" });
  expect(sep).toHaveAttribute("data-state", "error");
});

it("SA-THR-13: disables ArchivedBanner Fork while in flight and prevents duplicate fork requests", async () => {
  load([user("Prompt")]);
  let resolveFork!: (child: Thread) => void;
  const forkSpy = vi.spyOn(api, "forkThread").mockReturnValue(new Promise<Thread>((resolve) => { resolveFork = resolve; }));
  render(<ArchivedBanner thread={thread} />);
  const btn = screen.getByRole("button", { name: "Fork to new thread" });
  fireEvent.click(btn);
  fireEvent.click(btn);
  expect(forkSpy).toHaveBeenCalledTimes(1);
  expect(btn).toBeDisabled();
  expect(btn).toHaveAttribute("aria-busy", "true");
  await act(async () => { resolveFork({ ...thread, id: "child-1" }); });
  await waitFor(() => expect(btn).toBeEnabled());
  forkSpy.mockRestore();
});

it("SA-THR-13: disables GoalLine Pause and Clear while in flight and prevents duplicate goal commands", async () => {
  let resolveRun!: (value: Run) => void;
  const startSpy = vi.spyOn(api, "startRun").mockReturnValue(new Promise<Run>((resolve) => { resolveRun = resolve; }));
  const goalThread: Thread = { ...thread, goal: { objective: "Ship fix", status: "active", tokens_used: 0n, token_budget: null, seconds_used: 0n } };
  render(<GoalLine thread={goalThread} canPause />);
  const pauseBtn = screen.getByRole("button", { name: "Pause" });
  const clearBtn = screen.getByRole("button", { name: "Clear" });
  fireEvent.click(pauseBtn);
  fireEvent.click(pauseBtn);
  fireEvent.click(clearBtn);
  expect(startSpy).toHaveBeenCalledTimes(1);
  expect(pauseBtn).toBeDisabled();
  expect(clearBtn).toBeDisabled();
  await act(async () => { resolveRun(running); });
  await waitFor(() => expect(pauseBtn).toBeEnabled());
  expect(clearBtn).toBeEnabled();
  startSpy.mockRestore();
});

const goalOf = (objective: string, active_run: Run | null = running): Thread => ({
  ...thread, active_run, goal: { objective, status: "active", tokens_used: 0n, token_budget: null, seconds_used: 0n },
});
const queuedMsg = (id: string, prompt: string): QueuedMessage => ({
  id, thread_id: "t", prompt, attachment_ids: [], held: false, created_at: "",
});

it("UX-1018: idle GoalLine Clear sends /goal clear immediately without checking the queue", async () => {
  const queueSpy = vi.spyOn(api, "queue");
  const startSpy = vi.spyOn(api, "startRun").mockResolvedValue(running);
  render(<GoalLine thread={goalOf("Ship fix", null)} canPause={false} />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  await waitFor(() => expect(startSpy).toHaveBeenCalledWith("t", "/goal clear"));
  expect(queueSpy).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("UX-1018: blocks queuing /goal clear when a replacement /goal is already queued, preserving goal B", async () => {
  vi.spyOn(api, "queue").mockResolvedValue([queuedMsg("q1", "/goal Build dashboard")]);
  const enqueueSpy = vi.spyOn(api, "enqueue").mockResolvedValue(queuedMsg("q2", "/goal clear"));
  const view = render(<GoalLine thread={goalOf("Ship fix")} canPause />);
  const clearBtn = screen.getByRole("button", { name: "Clear" });
  clearBtn.focus();
  fireEvent.click(clearBtn);
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent("Ship fix");
  expect(dialog).toHaveTextContent("Build dashboard");
  expect(enqueueSpy).not.toHaveBeenCalled();
  const closeBtn = within(dialog).getByRole("button", { name: "Close" });
  expect(closeBtn).toHaveFocus();
  fireEvent.click(closeBtn);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(clearBtn).toHaveFocus());
  view.rerender(<GoalLine thread={goalOf("Build dashboard")} canPause />);
  expect(screen.getByText(/Goal: Build dashboard/)).toBeVisible();
  expect(enqueueSpy).not.toHaveBeenCalled();
});

it("UX-1018: requires ConfirmDialog with Cancel focus during an active run before queuing /goal clear", async () => {
  vi.spyOn(api, "queue").mockResolvedValue([queuedMsg("q1", "Check tests too")]);
  const enqueueSpy = vi.spyOn(api, "enqueue").mockResolvedValue(queuedMsg("q2", "/goal clear"));
  render(<GoalLine thread={goalOf("Ship fix")} canPause />);
  const clearBtn = screen.getByRole("button", { name: "Clear" });
  fireEvent.click(clearBtn);
  const dialog = await screen.findByRole("dialog");
  expect(enqueueSpy).not.toHaveBeenCalled();
  expect(dialog).toHaveTextContent("Ship fix");
  expect(dialog).toHaveTextContent(/1 message is queued ahead of it/i);
  const cancelBtn = within(dialog).getByRole("button", { name: "Cancel" });
  expect(cancelBtn).toHaveFocus();
  fireEvent.click(cancelBtn);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(clearBtn).toHaveFocus());
  expect(enqueueSpy).not.toHaveBeenCalled();
  fireEvent.click(clearBtn);
  fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Queue clear" }));
  await waitFor(() => expect(enqueueSpy).toHaveBeenCalledWith("t", "/goal clear", []));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("UX-1018: disables confirmation and alerts when the goal changes while the dialog is open", async () => {
  vi.spyOn(api, "queue").mockResolvedValue([]);
  const enqueueSpy = vi.spyOn(api, "enqueue").mockResolvedValue(queuedMsg("q2", "/goal clear"));
  const view = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  const dialog = await screen.findByRole("dialog");
  view.rerender(<GoalLine thread={goalOf("Goal B")} canPause />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent("Goal B");
  expect(within(dialog).getByRole("button", { name: "Queue clear" })).toBeDisabled();
  expect(enqueueSpy).not.toHaveBeenCalled();
  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("UX-1018: enforces in-flight lock, shows alert errors, and ignores stale or unmounted queue replies", async () => {
  let resolveQueue!: (items: QueuedMessage[]) => void;
  let rejectQueue!: (err: unknown) => void;
  const queueSpy = vi.spyOn(api, "queue")
    .mockImplementationOnce(() => new Promise<QueuedMessage[]>((res) => { resolveQueue = res; }))
    .mockImplementationOnce(() => new Promise<QueuedMessage[]>((_, rej) => { rejectQueue = rej; }))
    .mockResolvedValueOnce([]).mockResolvedValueOnce([])
    .mockImplementationOnce(() => new Promise<QueuedMessage[]>((res) => { resolveQueue = res; }));
  const enqueueSpy = vi.spyOn(api, "enqueue").mockRejectedValueOnce(new ApiFailure("unavailable", "Queue offline", 503));
  const view = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  const clearBtn = screen.getByRole("button", { name: "Clear" });
  const pauseBtn = screen.getByRole("button", { name: "Pause" });
  fireEvent.click(clearBtn);
  fireEvent.click(clearBtn);
  fireEvent.click(pauseBtn);
  expect(queueSpy).toHaveBeenCalledTimes(1);
  expect(clearBtn).toBeDisabled();
  expect(pauseBtn).toBeDisabled();
  expect(clearBtn).toHaveAttribute("aria-busy", "true");
  view.unmount();
  await act(async () => { resolveQueue([]); });
  expect(screen.queryByRole("dialog")).toBeNull();
  const view2 = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  await act(async () => { rejectQueue(new ApiFailure("boom", "Queue read failed", 500)); });
  expect(await screen.findByRole("alert")).toHaveTextContent("Queue read failed");
  expect(enqueueSpy).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "Queue clear" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Queue offline");
  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  view2.rerender(<GoalLine thread={{ ...goalOf("Goal A"), id: "t-other" }} canPause />);
  await act(async () => { resolveQueue([]); });
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("UX-1018: parses and summarizes queued /goal commands matching RunKind rules", () => {
  expect(parseQueuedGoalCommand("/goal B")).toEqual({ kind: "set", objective: "B" });
  expect(parseQueuedGoalCommand("  /goal   clear  ")).toEqual({ kind: "clear" });
  expect(parseQueuedGoalCommand("/goal pause")).toEqual({ kind: "pause" });
  expect(parseQueuedGoalCommand("/goal resume")).toEqual({ kind: "resume" });
  expect(parseQueuedGoalCommand("/goal   ")).toBeNull();
  expect(parseQueuedGoalCommand("please /goal B")).toBeNull();
  expect(inspectGoalQueue([queuedMsg("1", "/goal B"), queuedMsg("2", "/goal clear")])).toEqual({
    queuedCount: 2, replacementGoal: "B", hasQueuedClear: true, hasQueuedControl: false,
  });
  expect(inspectGoalQueue([queuedMsg("1", "/goal clear"), queuedMsg("2", "/goal B")])).toEqual({
    queuedCount: 2, replacementGoal: "B", hasQueuedClear: false, hasQueuedControl: false,
  });
});

it("UX-1018: clears pending dialog when goal becomes null and guards TOCTOU / double-click / in-flight goal change", async () => {
  vi.spyOn(api, "queue").mockResolvedValueOnce([]);
  const view = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  await screen.findByRole("dialog");
  view.rerender(<GoalLine thread={{ ...thread, active_run: running, goal: undefined }} canPause />);
  expect(screen.queryByRole("dialog")).toBeNull();
  view.rerender(<GoalLine thread={goalOf("Goal B")} canPause />);
  expect(screen.queryByRole("dialog")).toBeNull();
  view.unmount();

  vi.spyOn(api, "queue").mockResolvedValueOnce([]).mockResolvedValueOnce([queuedMsg("q1", "/goal Goal B")]);
  const enqueueSpy = vi.spyOn(api, "enqueue");
  const view2 = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Queue clear" }));
  await waitFor(() => expect(screen.getByRole("dialog")).toHaveTextContent("Goal B"));
  expect(within(screen.getByRole("dialog")).getByRole("button", { name: "Close" })).toBeVisible();
  expect(enqueueSpy).not.toHaveBeenCalled();
  view2.unmount();

  let resolveEnqueue!: (m: QueuedMessage) => void;
  vi.spyOn(api, "queue").mockResolvedValue([]);
  enqueueSpy.mockImplementationOnce(() => new Promise<QueuedMessage>((res) => { resolveEnqueue = res; }));
  const view3 = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  const queueClearBtn = within(await screen.findByRole("dialog")).getByRole("button", { name: "Queue clear" });
  fireEvent.click(queueClearBtn);
  fireEvent.click(queueClearBtn);
  await waitFor(() => expect(enqueueSpy).toHaveBeenCalledTimes(1));
  await act(async () => { resolveEnqueue(queuedMsg("q2", "/goal clear")); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  view3.unmount();

  let resolveInFlight!: (items: QueuedMessage[]) => void;
  vi.spyOn(api, "queue").mockImplementationOnce(() => new Promise<QueuedMessage[]>((res) => { resolveInFlight = res; }));
  const view4 = render(<GoalLine thread={goalOf("Goal A")} canPause />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  view4.rerender(<GoalLine thread={goalOf("Goal B")} canPause />);
  await act(async () => { resolveInFlight([]); });
  expect(await screen.findByRole("alert")).toHaveTextContent("Goal B");
  expect(screen.queryByRole("dialog")).toBeNull();
});
