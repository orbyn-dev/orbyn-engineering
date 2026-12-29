import * as family from "../../family";
import * as returns from "../background/workerReturn";
import { makeTestThread } from "../tests/threadFixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { WorkerTranscript } from "../trail/blocks/WorkerTranscript";
import { useRef } from "react";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { QueuedMessage, Thread } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import type { ToolItem } from "../../../product/timeline/types";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { QueuedMessages } from "../messages/QueuedMessages";
import { SubagentBar, SubagentChips } from "./SubagentBar";
import { TimelineThread } from "../timeline/timelineThread";
import { callRuns } from "../tools/toolCalls";
import { TrailRun } from "../trail/ToolTrail";

afterEach(() => {
  vi.restoreAllMocks();
  forgetOpenState();
  useThreadLogs.setState({ logs: {} });
});

const queued = (id: string, prompt: string): QueuedMessage => ({
  id,
  thread_id: "frame-subagents-thread",
  prompt,
  attachment_ids: [],
  held: false,
  created_at: "",
});

it("subagents: draws one chip per subagent with its name and status word, and queued rows with their four actions", () => {
  vi.spyOn(api, "removeQueued").mockResolvedValue(undefined as never);
  render(
    <>
      <SubagentChips
        agents={[
          { id: "s1", tool: "Subagent", status: "running", agentPath: "Explore" },
          { id: "s2", tool: "Subagent", status: "running", agentPath: "Test runner" },
          { id: "s3", tool: "Subagent", status: "completed", agentPath: "Review" },
        ]}
      />
      <QueuedMessages
        threadId="frame-subagents-thread"
        running
        canSteer
        items={[queued("q1", "Also check the signup redirect"), queued("q2", "Use the same rule for the OAuth callback")]}
        onChange={() => undefined}
      />
    </>,
  );
  const chips = within(screen.getByRole("list", { name: "Subagents" })).getAllByRole("listitem");
  expect(chips.map((chip) => [...chip.querySelectorAll("span")].map((part) => part.textContent).join(" "))).toEqual(["Explore running", "Test runner running", "Review completed"]);
  expect(chips.map((chip) => chip.getAttribute("data-state"))).toEqual(["running", "running", "done"]);
  const queue = screen.getByLabelText("Queued messages");
  expect(within(queue).getByText("Queued · sends when this turn ends")).toBeVisible();
  for (const prompt of ["Also check the signup redirect", "Use the same rule for the OAuth callback"]) {
    expect(within(queue).getByText(prompt)).toBeVisible();
    for (const verb of ["Add to the running turn", "Edit", "Send now", "Remove"]) {
      expect(within(queue).getByRole("button", { name: `${verb}: ${prompt}` })).toBeEnabled();
    }
  }
});

it("keeps same-name siblings with a shared activity id distinct after replay and reordering", async () => {
  const user = userEvent.setup();
  const agent = { id: "call-b", tool: "Task", status: "completed", agentPath: "Reviewer" };
  const first = { ...agent, parentToolCallId: "call-a", agentThreadId: "a", recentText: "First result" };
  const second = { ...agent, agentThreadId: "b", recentText: "Second result" };
  const { rerender } = render(<SubagentChips agents={[first, second]} />);
  const buttons = screen.getAllByRole("button", { name: /Reviewer/ });
  await user.click(buttons[1]!);
  expect(screen.getByRole("region", { name: "Reviewer details" })).toHaveTextContent("Second result");
  expect(buttons[0]).toHaveAttribute("aria-expanded", "false");
  rerender(<SubagentChips agents={[second, first]} />);
  expect(screen.getByRole("region", { name: "Reviewer details" })).toHaveTextContent("Second result");
});

it("subagents: shows subagent model/effort on chips and toggles inspectable details on click", async () => {
  const user = userEvent.setup();
  render(
    <SubagentChips
      agents={[
        {
          id: "s1",
          tool: "Agent",
          status: "running",
          agentPath: "Explore",
          model: "Haiku 4.5",
          effort: "low",
          toolCount: 4,
          recentTools: ["Read", "Grep"],
          recentText: "Scanning redirect handlers",
          transcriptPath: "/tmp/subagents/s1.jsonl",
        },
      ]}
    />,
  );
  const trigger = screen.getByRole("button", { name: /Explore.*Haiku 4\.5.*low.*running/i });
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("region", { name: "Explore details" })).toBeNull();

  await user.click(trigger);
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  const details = screen.getByRole("region", { name: "Explore details" });
  expect([...details.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual([
    "Model",
    "Haiku 4.5 · low",
    "Used",
    "4 tool calls",
    "Tools",
    "Read, Grep",
    "Activity",
    "Scanning redirect handlers",
  ]);
  expect(details).toHaveTextContent("Transcript unavailable.");
  expect(details).not.toHaveTextContent(".jsonl");

  await user.click(trigger);
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("region", { name: "Explore details" })).toBeNull();
});

it("tc-subagent: classifies native harness subagent tool names and shows model, effort, tool count, and nested activity", async () => {
  const base = Date.parse("2026-11-08T10:00:00.000Z");
  const at = (ms: number) => new Date(base + ms).toISOString();
  const subCall = (seq: number, name: string, args: unknown, ms: number, extra: Partial<ToolItem> = {}): ToolItem => ({
    kind: "tool",
    key: `tool:${name}:${seq}`,
    callId: `sub-call-${seq}`,
    seq,
    runId: "r",
    ts: at(0),
    endedAt: at(ms),
    name,
    args: JSON.stringify(args),
    output: "",
    result: "ok",
    done: true,
    exitCode: null,
    outcome: "success",
    ...extra,
  });

  const explored = subCall(
    1,
    "spawn_agent",
    { agent: "Explore", description: "Audit SSE mux", model: "Haiku 4.5" },
    41_000,
    { result: "4 files, 2 need changes" },
  );
  const kiro = subCall(2, "invoke_subagent", { agent_name: "Reviewer", task: "Check tests" }, 2_000);
  const acp = subCall(3, "delegate_task", { name: "Scout" }, 1_000);
  const copilot = subCall(4, "runSubagent", { name: "Verifier" }, 1_000);

  useThreadLogs.setState({
    logs: {
      t1: {
        ...emptyLog,
        subagents: [
          {
            id: "sub-call-1",
            parentToolCallId: "sub-call-1",
            tool: "Grep",
            status: "completed",
            agentPath: "Explore",
            model: "Haiku 4.5",
            effort: "high",
            toolCount: 9,
            recentTools: ["Read", "Grep"],
            recentText: "Checked stream_mux.rs",
            transcriptPath: "/tmp/subagents/explore.jsonl",
          },
        ],
      },
    },
  });

  render(
    <TimelineThread value="t1">
      <OpenStateScope value="t1">
        <section className="steps tc">
          {callRuns([explored, kiro, acp, copilot]).map((run) => (
            <div className="tg" key={run.key}>
              <TrailRun run={run} live={false} />
            </div>
          ))}
        </section>
      </OpenStateScope>
    </TimelineThread>,
  );

  const rows = [...document.querySelectorAll<HTMLButtonElement>("button.tcr")].filter((row) => !row.closest("[hidden]"));
  expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual([
    "Subagent Explore 41s",
    "Subagent Reviewer 2.0s",
    "Subagent Scout 1.0s",
    "Subagent Verifier 1.0s",
  ]);
  await act(async () => rows[0]!.click());
  const block = rows[0]!.closest<HTMLElement>(".tcw")!.querySelector<HTMLElement>(".cb")!;
  expect(block.querySelector(".cm .cx")).toHaveTextContent("Explore · Haiku 4.5 · high");
  expect([...block.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual([
    "Task",
    "Audit SSE mux",
    "Result",
    "4 files, 2 need changes",
    "Used",
    "9 tool calls · 41s",
    "Tools",
    "Read, Grep",
    "Activity",
    "Checked stream_mux.rs",
  ]);
  expect(block).toHaveTextContent("Transcript unavailable.");
  expect(block).not.toHaveTextContent(".jsonl");
});

it("UX-485: SubagentBar renders model, effort, state, nowrap autonomy note, and Open parent navigation", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/threads/sub-1";
  const baseThread = {
    id: "sub-1",
    project_id: "p1",
    title: "Explore",
    engine: "claude",
    model: "Haiku 4.5",
    effort: "high",
    active_run: null,
    last_run_state: "completed",
    lifecycle: { relation: "subagent", parent_thread_id: "parent-1" },
  } as unknown as Thread;

  const { container, rerender } = render(<SubagentBar thread={baseThread} />);
  const bar = screen.getByRole("status");
  expect(bar).toHaveTextContent("Haiku 4.5");
  expect(bar).toHaveTextContent("high");
  expect(bar).toHaveTextContent("Completed");
  expect(container.querySelector(".subagent-bar-note")).toHaveTextContent("Runs on its own");
  await user.click(within(bar).getByRole("button", { name: "Open parent" }));
  expect(window.location.hash).toBe("#/threads/parent-1");

  rerender(<SubagentBar thread={{ ...baseThread, effort: undefined, lifecycle: { relation: "subagent", parent_thread_id: null } } as unknown as Thread} />);
  expect(within(screen.getByRole("status")).queryByRole("button", { name: "Open parent" })).toBeNull();
  expect(container.querySelector(".subagent-bar-note")).toHaveTextContent("Runs on its own");
});

it.each(["a", "b", "denied", "wrong project", "retry", "race", "live", "completed while away"])("checks the exact reviewer on activation · %s", async (choice) => {
  const parent = makeTestThread({ id: "parent", project_id: "project" });
  const subagents = ["a", "b"].map((id) => ({
    id: "shared", parentToolCallId: "call-" + id, agentThreadId: id, agentPath: "Reviewer", tool: "Task", status: "completed",
  }));
  const children = subagents.map(({ agentThreadId }) => makeTestThread({
    id: agentThreadId, project_id: "project", lifecycle: { parent_thread_id: parent.id, relation: "subagent" },
  }));
  const tree = { thread_id: parent.id, root_thread_id: parent.id, threads: [parent, ...children] };
  const read = vi.spyOn(family, "readFamily").mockResolvedValue(tree);
  const open = vi.spyOn(returns, "openWorkerTranscript").mockImplementation(() => {});
  window.location.hash = "#/threads/parent";
  useWorkspace.setState({ threads: { parent }, missingThreads: {} });
  useThreadLogs.setState({ logs: { parent: { ...emptyLog, subagents } } });
  if (choice === "live" || choice === "completed while away") {
    open.mockRestore();
    function LiveParent({ busy = true }: { busy?: boolean }) {
      const box = useRef<HTMLDivElement>(null);
      const origin = returns.useWorkerReturn("parent", box);
      return <div className="thread-layout">
        <div className="transcript" tabIndex={0} ref={box} data-restored={origin?.anchor?.key}><div data-entry="reading" /></div>
        {busy && <SubagentChips parentId="parent" agents={subagents} />}
      </div>;
    }
    const view = render(<LiveParent />);
    await userEvent.click(screen.getAllByRole("button", { name: /Reviewer/ })[1]!);
    const trigger = await screen.findByRole("button", { name: "Open transcript for Reviewer" });
    await userEvent.click(trigger);
    expect(location.hash).toBe("#/threads/b");
    view.rerender(<SubagentBar thread={children[1]!} />);
    history.back();
    await waitFor(() => expect(location.hash).toBe("#/threads/parent"));
    view.rerender(<LiveParent busy={choice === "live"} />);
    expect(view.container.querySelector(".transcript")).toHaveAttribute("data-restored", "reading");
    await waitFor(() => expect(choice === "live"
      ? screen.getAllByRole("button", { name: /Reviewer/ })[1]
      : view.container.querySelector(".transcript")).toHaveFocus());
    return;
  }
  render(<>{subagents.map((agent) => <WorkerTranscript key={agent.agentThreadId} parentId="parent"
    agent={agent} callId={agent.parentToolCallId} task={"Check " + agent.agentThreadId} />)}</>);
  const id = choice === "b" ? "b" : "a";
  const button = await screen.findByRole("button", { name: "Open transcript for Check " + id });
  if (choice === "race") {
    let finish!: (answer: typeof tree) => void;
    read.mockReturnValueOnce(new Promise((done) => { finish = done; }));
    await userEvent.click(button);
    const newer = screen.getByRole("button", { name: "Open transcript for Check b" });
    await userEvent.click(newer);
    await act(async () => finish(tree));
    expect(open).toHaveBeenCalledExactlyOnceWith("parent", "call-b", "b", newer);
    return;
  }
  if (choice === "denied") read.mockRejectedValueOnce(new Error("403"));
  if (choice === "wrong project") read.mockResolvedValueOnce({ ...tree, threads: [parent, { ...children[0]!, project_id: "other" }] });
  if (choice === "retry") useThreadLogs.setState({ logs: { parent: { ...emptyLog, subagents: subagents.slice(1) } } });
  await userEvent.click(button);
  if (choice === "a" || choice === "b") {
    expect(open).toHaveBeenCalledWith("parent", "call-" + id, id, button);
    expect(read).toHaveBeenCalledTimes(3);
  } else {
    expect(await screen.findByRole("status")).toHaveTextContent("Transcript unavailable.");
    expect(open).not.toHaveBeenCalled();
  }
});
