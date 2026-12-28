import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoiceGoal, parallelInvoiceGoal } from "../../../../mock/crewGoal";
import { ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { parseRoute, routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import * as channel from "./crewChannelApi";
import { CrewGoalActivity } from "./CrewGoalActivity";
import { attemptBars, formatTimelineDuration, goalActivitySummary, goalRows, goalWindow, rowTimelineSummary } from "./goalRows";
import { resetPendingStopsForTests } from "../writes/pendingStops";

const thread: Thread = {
  id: "t-done", project_id: "p-app", title: "Export invoices", engine: "claude", model: "opus", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null,
  created_at: "", updated_at: "", lifecycle: {
    pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised",
  },
};

const now = Date.parse("2026-12-13T13:20:00Z");
const goal = invoiceGoal(now);
const snapshot = { thread_id: thread.id, state: "dispatched" as const, bots: [], goal };

beforeEach(() => {
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  useConnection.setState({ remote: false });
  vi.spyOn(channel, "getThreadBots").mockResolvedValue(snapshot);
  vi.spyOn(channel, "subscribeThreadChannel").mockReturnValue(() => {});
});
afterEach(() => {
  resetPendingStopsForTests();
  vi.restoreAllMocks();
});

describe("Crew goal history", () => {
  it("projects only explicit prerequisites, preserves both attempts and excludes superseded checks", () => {
    const rows = goalRows(goal);
    expect(rows.find((row) => row.step.id === "csv")?.state).toBe("superseded");
    expect(rows.find((row) => row.step.id === "review")?.waitingFor.map((step) => step.id)).toEqual(["csv", "examples"]);
    expect(rows.find((row) => row.step.id === "boundary")).toMatchObject({ state: "recovering", attempts: [{ state: "succeeded" }, { state: "running" }] });
    expect(rows.find((row) => row.step.id === "docs")).toMatchObject({ state: "queued", waitingFor: [] });
  });

  it("counts current distinct workers and queued steps, never old retries or incomplete starts", () => {
    const running = goal.attempts.find((attempt) => attempt.state === "running")!;
    const extra = { ...running, task_id: "next", bot_id: "web", step_id: "dates" };
    const summary = (...attempts: typeof goal.attempts) =>
      goalActivitySummary({ ...goal, attempts: [...goal.attempts, ...attempts] });
    expect(summary()).toBe("1 bot working · 1 task queued");
    expect(summary(extra)).toBe("2 bots working in parallel · 1 task queued");
    expect(summary({ ...extra, bot_id: running.bot_id })).toBe(summary());
    expect(summary({ ...extra, started_at: null })).toBe(summary());
    expect(summary({ ...extra, ended_at: goal.updated_at })).toBe(summary());
    expect(summary({ ...extra, superseded_at: goal.updated_at })).toBe(summary());
    expect(summary(extra, { ...extra, task_id: "retry", state: "queued", started_at: null }))
      .toBe("1 bot working · 2 tasks queued");
    expect(goalActivitySummary({ ...goal, attempts: [] })).toBe("");
    expect(goalActivitySummary({ ...goal, attempts: [running] })).toBe("1 bot working");
    expect(goalActivitySummary({ ...goal, state: "stopped" })).toBe("");
  });

  async function checkInactiveAttempts() {
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Fix date boundary/ }));
    const details = screen.getByRole("region", { name: "Task evidence" });
    expect(details).toHaveTextContent("Attempt 2 · Kai");
    expect(details).not.toHaveTextContent(/Working|Executing/);
    const attempts = screen.getByText(/^Attempts \(/);
    await user.click(attempts);
    const history = attempts.closest("details")!;
    expect(history.open).toBe(true);
    expect(history).not.toHaveTextContent(/Running|Executing/);
    expect(history).toHaveTextContent("Unknown");
  }

  it("hides the live count when the stream goes stale while retaining the timeline", async () => {
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await screen.findByText("1 bot working · 1 task queued");
    const handlers = vi.mocked(channel.subscribeThreadChannel).mock.calls[0]![1];
    act(() => handlers.onError?.(new Error("disconnected")));
    expect(screen.queryByText(/bot working/)).toBeNull();
    const strip = screen.getByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).not.toHaveTextContent(/executing|queued|waiting/i);
    expect(screen.getByRole("group", { name: "Parallel run tasks" })).not.toHaveTextContent("Executing");
    await checkInactiveAttempts();
    expect(screen.getByRole("radio", { name: "Timeline" })).toBeVisible();
  });

  it("scales overlapping starts on a single clock and leaves missing evidence blank", () => {
    const range = goalWindow(goal, now)!;
    const [web, api] = goal.attempts;
    expect(attemptBars(web!, range)).toEqual([{ state: "queued", left: 0, width: 5 }, { state: "succeeded", left: 5, width: 30 }]);
    expect(attemptBars(api!, range)[1]).toEqual({ state: "succeeded", left: 10, width: 30 });
    expect(attemptBars({ ...web!, started_at: null }, range)).toEqual([]);
    expect(attemptBars({ ...web!, started_at: "unknown" }, range)).toEqual([]);
    expect(goalWindow({ ...goal, created_at: "unknown" }, now)).toBeNull();
  });

  it("keeps execution history in view and restores keyboard focus after reading the evidence", async () => {
    const user = userEvent.setup();
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    const first = await screen.findByRole("button", { name: /Check CSV download.*Mira/ });
    expect(screen.getByText("Codex · GPT-6 · medium effort")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Document date ranges/ })).toHaveTextContent("Waiting for a project worker slot.");
    first.focus();
    await user.keyboard("{ArrowDown}{Enter}");
    const details = screen.getByRole("region", { name: "Task evidence" });
    expect(details).toHaveFocus();
    expect(details).toHaveTextContent("Waiting for Check CSV download, Check documentation examples");
    await user.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: /^Review changes/ })).toHaveFocus();
    await user.click(screen.getByRole("radio", { name: "Timeline" }));
    expect(details).toHaveTextContent("Review changes");
    await user.click(screen.getByRole("button", { name: /Fix date boundary/ }));
    expect(details).toHaveTextContent("Attempt 1");
    expect(details).toHaveTextContent("Attempt 2");
    expect(details).toHaveTextContent("Outdated");
    expect(details).toHaveTextContent("Use the account time zone");
  });

  it("refreshes after an event, refuses controls on a remote session and releases the stream", async () => {
    const stop = vi.fn();
    const subscribe = vi.mocked(channel.subscribeThreadChannel).mockReturnValue(stop);
    useConnection.setState({ remote: true });
    const view = render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await screen.findByText("Improve invoice exports");
    expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: { ...goal, state: "paused" } });
    act(() => subscribe.mock.calls[0]![1].onEvent?.({ ...snapshot, timestamp: goal.updated_at }, "update"));
    expect(await screen.findByText(/New assignments are paused/)).toBeInTheDocument();
    view.unmount();
    expect(stop).toHaveBeenCalledOnce();
  });

  it.each(["remote access", "a stopped goal"])("requires fresh Stop confirmation after %s", async (reason) => {
    const user = userEvent.setup();
    const control = vi.spyOn(channel, "controlCrewGoal").mockResolvedValue({ ...goal, state: "stopped" });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await user.click(await screen.findByRole("button", { name: "Stop" }));
    await screen.findByRole("dialog");
    const setEligible = (eligible: boolean) => {
      if (reason === "remote access") {
        act(() => useConnection.setState({ remote: !eligible }));
      } else {
        vi.mocked(channel.getThreadBots).mockResolvedValue(eligible ? snapshot : { ...snapshot, goal: { ...goal, state: "stopped" } });
        const handlers = vi.mocked(channel.subscribeThreadChannel).mock.calls[0]![1];
        act(() => handlers.onEvent?.({ ...snapshot, timestamp: goal.updated_at }, "update"));
      }
    };
    setEligible(false);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    setEligible(true);
    const stop = await screen.findByRole("button", { name: "Stop" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(control).not.toHaveBeenCalled();
    await user.click(stop);
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Stop goal" }));
    expect(control).toHaveBeenCalledExactlyOnceWith(thread.id, goal.id, "stop");
  });

  it("controls only the bound goal, and stopping requires confirmation", async () => {
    const user = userEvent.setup();
    const control = vi.spyOn(channel, "controlCrewGoal").mockResolvedValue({ ...goal, state: "paused" });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await user.click(await screen.findByRole("button", { name: "Pause" }));
    expect(control).toHaveBeenCalledWith(thread.id, goal.id, "pause");
    control.mockResolvedValue({ ...goal, state: "active" });
    await user.click(await screen.findByRole("button", { name: "Resume" }));
    expect(control).toHaveBeenCalledWith(thread.id, goal.id, "resume");
    await user.click(screen.getByRole("button", { name: "Stop" }));
    const dialog = await screen.findByRole("dialog");
    expect(control).toHaveBeenCalledTimes(2);
    control.mockResolvedValue({ ...goal, state: "stopped" });
    await user.click(within(dialog).getByRole("button", { name: "Stop goal" }));
    expect(control).toHaveBeenCalledWith(thread.id, goal.id, "stop");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop" })).toBeNull());
  });

  it("shows planning without a grid and allows only Stop", async () => {
    const planning = { ...goal, state: "planning", plan: { ...goal.plan, steps: [] }, attempts: [] };
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: planning });
    const control = vi.spyOn(channel, "controlCrewGoal").mockResolvedValue({ ...planning, state: "stopped" });
    const user = userEvent.setup();
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await screen.findByText(/preparing the plan/);
    expect(screen.queryByRole("radio", { name: "Timeline" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Stop" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Stop goal" }));
    expect(control).toHaveBeenCalledWith(thread.id, goal.id, "stop");
    await screen.findByText(/Parallel runs · Stopped/);
    expect(screen.queryByRole("button", { name: /Try again|Start a new goal/ })).toBeNull();
    expect(screen.queryByText(/Waiting for the lead/)).toBeNull();
  });

  it.each([["plan_failed", "Try again"], ["exhausted", "Start a new goal"]] as const)(
    "restarts %s only by explicit request bound to the displayed goal",
    async (state, label) => {
      vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined);
      const failed = state === "exhausted" ? { ...goal, state } : { ...goal, state, plan: { ...goal.plan, steps: [] }, attempts: [] };
      vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: failed });
      const start = vi.spyOn(channel, "startCrewGoal").mockResolvedValue({
        id: "retry", thread_id: thread.id, state: "admitted", error: null, started_at: "", ended_at: null,
      });
      const user = userEvent.setup();
      render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
      const restart = await screen.findByRole("button", { name: label });
      expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
      expect(start).not.toHaveBeenCalled();
      vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: { ...goal, id: "replacement" } });
      await user.click(restart);
      expect(start).toHaveBeenCalledWith(thread.id, [
        "Run as a Crew goal", "Objective: " + goal.plan.objective, "Acceptance: " + goal.plan.acceptance, "Delivery: pr",
      ].join("\n"), goal.id);
      expect(await screen.findByRole("button", { name: "Pause" })).toBeEnabled();
    },
  );

  it("shows the service readiness error and refreshes without silently retrying", async () => {
    vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined);
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: { ...goal, state: "exhausted" } });
    const start = vi.spyOn(channel, "startCrewGoal").mockRejectedValue(new ApiFailure("thread_busy", "Finish the current turn.", 409));
    const user = userEvent.setup();
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await user.click(await screen.findByRole("button", { name: "Start a new goal" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Finish the current turn.");
    expect(channel.getThreadBots).toHaveBeenCalledTimes(2);
    expect(start).toHaveBeenCalledOnce();
  });

  it.each(["planning", "plan_failed", "exhausted"])("keeps %s read-only remotely", async (state) => {
    useConnection.setState({ remote: true });
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: { ...goal, state } });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await screen.findByText("Improve invoice exports");
    expect(screen.queryByRole("button", { name: /Stop|Try again|Start a new goal/ })).toBeNull();
  });

  it("withholds goal evidence and controls from a mismatched live channel", async () => {
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, thread_id: "foreign" });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    expect(await screen.findByText("Couldn’t verify this goal’s thread.")).toBeVisible();
    expect(screen.queryByText(goal.plan.objective)).toBeNull();
    expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
  });

  it("round-trips a selected thread and will not query a goal from another project", () => {
    const route = { name: "crew", tab: "activity", repo: "p-app", goal: thread.id } as const;
    expect(parseRoute(routeHref(route))).toEqual(route);
    render(<CrewGoalActivity projectId="other" requested={thread.id} />);
    expect(screen.getByRole("status")).toHaveTextContent("unavailable");
    expect(channel.getThreadBots).not.toHaveBeenCalled();
  });

  it("does not present stale running records as live after completion", async () => {
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: { ...goal, state: "completed" } });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    const strip = await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent("0 executing");
    expect(strip).not.toHaveTextContent(/queued|waiting/i);
    expect(screen.getByRole("group", { name: "Parallel run unit states" })).not.toHaveTextContent("Executing");
    expect(screen.getByRole("group", { name: "Parallel run tasks" })).not.toHaveTextContent("Executing");
    await checkInactiveAttempts();
  });

  it("renders the Pass 610 writer-overlap summary, role bar, and expandable attempt history", async () => {
    const user = userEvent.setup();
    const parallel = parallelInvoiceGoal();
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: parallel });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);

    expect(await screen.findByRole("heading", { level: 3, name: "Up to 2 writers at once" })).toBeInTheDocument();
    const strip = screen.getByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent("0 executing");
    expect(strip).toHaveTextContent("Overlap 28.6 seconds");
    const roleBar = screen.getByRole("group", { name: "Role counts" });
    expect(within(roleBar).getByText("2 writers")).toBeInTheDocument();
    expect(within(roleBar).getByText("1 Reviewer")).toBeInTheDocument();
    expect(within(roleBar).getByText("1 QA")).toBeInTheDocument();
    expect(within(roleBar).getByText("Queue time excluded")).toBeInTheDocument();

    const summaryToggle = screen.getByText("Attempts (3)");
    const summaryEl = summaryToggle.closest("summary")!;
    const detailsEl = summaryToggle.closest("details")!;
    expect(detailsEl.open).toBe(false);
    await user.click(summaryToggle);
    expect(detailsEl.open).toBe(true);

    expect(within(detailsEl).getByText("be63ec")).toBeInTheDocument();
    expect(within(detailsEl).getByText("84949c")).toBeInTheDocument();
    expect(within(detailsEl).getByText("Superseded")).toBeInTheDocument();
    expect(within(detailsEl).getByText("Verification")).toBeInTheDocument();
    expect(within(detailsEl).getByText("Counted separately from writers")).toBeInTheDocument();

    // Deduplicated verification row labels: "QA" not "QA QA", "Reviewer" not "Reviewer Reviewer".
    const verRows = detailsEl.querySelectorAll(".cg-ver-row");
    expect(verRows).toHaveLength(2);
    expect(verRows[0]?.textContent).not.toContain("QAQA");
    expect(within(verRows[0] as HTMLElement).getAllByText("QA")).toHaveLength(1);
    expect(within(verRows[1] as HTMLElement).getAllByText("Reviewer")).toHaveLength(1);

    // Keyboard toggling on <summary> (Enter and Space).
    summaryEl.focus();
    expect(summaryEl).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(detailsEl.open).toBe(false);
    await user.keyboard(" ");
    expect(detailsEl.open).toBe(true);
  });

  it.each([
    [
      "single",
      {
        ...parallelInvoiceGoal(),
        attempts: parallelInvoiceGoal().attempts.filter((a) => a.bot_id !== "auto-builder-e436339c1a8d1127-2"),
      },
      "1 Builder",
      "1 QA",
    ],
    [
      "serial",
      {
        ...parallelInvoiceGoal(),
        attempts: [
          {
            ...parallelInvoiceGoal().attempts[0]!,
            superseded_at: null,
            started_at: "2026-12-13T09:40:10.000Z",
            ended_at: "2026-12-13T09:40:20.000Z",
          },
          {
            ...parallelInvoiceGoal().attempts[1]!,
            started_at: "2026-12-13T09:40:25.000Z",
            ended_at: "2026-12-13T09:40:35.000Z",
          },
        ],
      },
      "2 Builders · Serial",
      "No overlap",
    ],
    [
      "interrupted",
      {
        ...parallelInvoiceGoal(),
        state: "stopped",
      },
      "Pending reconciliation",
      "Interrupted",
    ],
    [
      "timing_omitted",
      {
        ...parallelInvoiceGoal(),
        attempts: [
          parallelInvoiceGoal().attempts[0]!,
          { ...parallelInvoiceGoal().attempts[1]!, ended_at: null },
        ],
      },
      "2 Builders",
      "Timing omitted",
    ],
  ])("renders edge state %s cleanly in the summary box and preserves goal.summary", async (_name, variant, expectedHeadline, expectedBadge) => {
    vi.mocked(channel.getThreadBots).mockResolvedValue({ ...snapshot, goal: variant });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    expect(await screen.findByRole("heading", { level: 3, name: expectedHeadline })).toBeInTheDocument();
    const summary = screen.getByRole("heading", { level: 3, name: expectedHeadline }).closest<HTMLElement>(".cg-sum-box")!;
    expect(within(summary).getByText(expectedBadge)).toBeVisible();
    expect(summary).not.toHaveTextContent(/active writers?|ran in parallel/);
    if (_name !== "interrupted") expect(summary.querySelector('[data-role="writer"]')).toBeNull();
    expect(screen.getByText(variant.summary!)).toBeInTheDocument();
  });

  it("keeps Crew Activity row title links at least 24px tall", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/home/styles/activityReports.css"), "utf8");
    expect(css).toMatch(/\.ch-pv-list\s+\.ch-pv-row-btn\s*\{[^}]*min-height:\s*24px;/s);
  });

  it("sizes the goal status column uniformly to fit Unknown evidence and uses non-negative disclosure summary margins", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/home/crewGoal.css"), "utf8");
    expect(css).toMatch(/\.cg-row\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1\.2fr\)\s+minmax\(0,\s*2fr\)\s+9rem;/s);
    expect(css).not.toMatch(/\.cg-disc-sum\s*\{[^}]*margin:\s*0\s+-\d+/s);
  });

  it("keeps goal Stop disabled across remount and sends at most one controlCrewGoal stop request", async () => {
    const user = userEvent.setup();
    let resolve!: (next: typeof goal) => void;
    const controlSpy = vi.spyOn(channel, "controlCrewGoal").mockImplementation(
      () => new Promise((res) => { resolve = res; }),
    );
    const first = render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await user.click(await screen.findByRole("button", { name: "Stop" }));
    await user.click(screen.getByRole("button", { name: "Stop goal" }));
    expect(controlSpy).toHaveBeenCalledTimes(1);
    expect(controlSpy).toHaveBeenCalledWith(thread.id, goal.id, "stop");

    first.unmount();

    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    const remountedStop = await screen.findByRole("button", { name: "Stopping…" });
    expect(remountedStop).toBeDisabled();
    await user.click(remountedStop);
    expect(controlSpy).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolve({ ...goal, state: "stopped" });
    });
    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Stopping…" })).toBeNull();
    });
  });

  it("UX-537: summarizes elapsed queue and work durations on timeline rows without live announcements", async () => {
    const user = userEvent.setup();
    const base = "2026-12-13T13:00:00Z";
    const sample = goal.attempts[0]!;
    expect(rowTimelineSummary([{ ...sample, queued_at: base, started_at: base, ended_at: "2026-12-13T13:01:00Z", state: "succeeded" }], now))
      .toBe("Queued 0 sec · Worked 1 min");
    expect(rowTimelineSummary([{ ...sample, queued_at: "unknown", started_at: base, ended_at: "2026-12-13T13:01:00Z", state: "succeeded" }], now))
      .toBe("Queue timing unavailable · Worked 1 min");
    expect(rowTimelineSummary([{ ...sample, queued_at: "unknown", started_at: null, ended_at: null, state: "failed" }], now))
      .toBe("Timing unavailable");
    expect(rowTimelineSummary([{ ...sample, queued_at: base, started_at: "2026-12-13T13:00:05Z", ended_at: "2026-12-13T13:00:25Z", state: "interrupted" }], now))
      .toBe("Queued 5 sec · Interrupted after 20 sec");
    expect(formatTimelineDuration(-5000)).toBe("0 sec");
    expect(rowTimelineSummary([{ ...sample, queued_at: base, started_at: base, ended_at: "2026-12-13T13:01:00Z", state: "unknown" }], now))
      .toBe("Queued 0 sec · Elapsed 1 min");
    const queuedAttempt = { ...sample, queued_at: "2026-12-13T13:18:00Z", started_at: null, ended_at: null, state: "queued" as const };
    expect(rowTimelineSummary([queuedAttempt], now, false)).toBe("Queued 2 min");
    expect(rowTimelineSummary([{ ...queuedAttempt, superseded_at: "2026-12-13T13:19:00Z" }], now, true))
      .toBe("Queued 1 min (Outdated)");
    expect(rowTimelineSummary([queuedAttempt, { ...sample, queued_at: "2026-12-13T13:19:00Z", started_at: "2026-12-13T13:19:30Z", ended_at: "2026-12-13T13:20:00Z", state: "succeeded" }], now, true))
      .toBe("Attempt 1: Queued 2 min · Attempt 2: Queued 30 sec, Worked 30 sec");

    const view = render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await user.click(await screen.findByRole("radio", { name: "Timeline" }));
    const list = within(screen.getByRole("group", { name: "Parallel run tasks" }));
    const csv = list.getByRole("button", { name: /^Check CSV download/ });
    expect(csv).toHaveAccessibleDescription(/Queued 1 min · Failed after 5 min/);
    expect(csv.querySelector(".cg-duration")).toHaveAttribute("aria-hidden", "true");
    const boundary = list.getByRole("button", { name: /^Fix date boundary/ });
    expect(boundary).toHaveAccessibleDescription(/Attempt 1: Queued 2 min, Worked 6 min \(Outdated\) · Attempt 2: Queued 1 min, Running .+ \(ongoing\)/);
    const docs = list.getByRole("button", { name: /^Document date ranges/ });
    expect(docs).toHaveAccessibleDescription(/Queued .+ \(ongoing\)/);
    const review = list.getByRole("button", { name: /^Review changes/ });
    expect(review).not.toHaveAttribute("aria-describedby");
    expect(csv.querySelector(".cg-duration")).not.toHaveAttribute("aria-live");
    expect(csv).not.toHaveAttribute("aria-live");

    // Exact timestamps stay in details and closing details restores focus to the row.
    await user.click(boundary);
    const details = screen.getByRole("region", { name: "Task evidence" });
    expect(details).toHaveFocus();
    expect(details.querySelectorAll("time").length).toBeGreaterThanOrEqual(3);
    await user.click(within(details).getByRole("button", { name: /Back to task/ }));
    expect(boundary).toHaveFocus();

    // Stale stream and stopped goal report elapsed queue duration without claiming (ongoing).
    const handlers = vi.mocked(channel.subscribeThreadChannel).mock.calls.at(-1)![1];
    act(() => handlers.onError?.(new Error("disconnected")));
    expect(docs).toHaveAccessibleDescription("Queued 0 sec");
    view.unmount();

    vi.mocked(channel.getThreadBots).mockResolvedValueOnce({
      ...snapshot,
      goal: { ...goal, state: "stopped", updated_at: new Date(now).toISOString() },
    });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    await user.click(await screen.findByRole("radio", { name: "Timeline" }));
    const stoppedDocs = within(screen.getByRole("group", { name: "Parallel run tasks" }))
      .getByRole("button", { name: /^Document date ranges/ });
    expect(stoppedDocs).toHaveAccessibleDescription("Queued 2 min");
  });
});
