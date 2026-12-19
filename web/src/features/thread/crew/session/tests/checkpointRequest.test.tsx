import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { SessionNotice } from "../../../../../generated/SessionNotice";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { checkpointDetailLines, checkpointWorkerLine } from "../sessionFormat";
import { noticeCopyOf } from "../sessionNotices";
import { buildWorkerRows } from "../sessionRows";
import { sessionCheckpointOf, type SessionCheckpoint } from "../sessionTypes";
import { WorkerSection } from "../WorkerSection";
import { NoticeSection } from "../NoticeSection";

const now = Date.parse("2026-12-16T11:10:00");
const requestedAt = "2026-12-16T10:56:00";
const acknowledgedAt = "2026-12-16T11:02:00";

const checkpoint = (over: Partial<SessionCheckpoint> = {}): SessionCheckpoint => ({
  state: "requested", requested_at: requestedAt, episode: "possible_stall", ...over,
});

const worker = (over: Partial<SessionWorker> & Pick<SessionWorker, "bot_id" | "bot_name"> & { checkpoint?: SessionCheckpoint }): SessionWorker => ({
  group: "running", status_label: "Working", queue_depth: 0, source: "channel", ...over,
});

const requestedWorker = worker({
  bot_id: "build", bot_name: "U2", role: "builder", worker_thread_id: "w-build", task_id: "T-controls", attempt_id: "T-controls", attempt_number: 2,
  checkpoint: checkpoint({ note: "Share what changed so far, no rush." }),
});
const acknowledgedWorker = worker({
  bot_id: "review", bot_name: "U3", role: "reviewer", group: "attention", status_label: "Needs permission",
  worker_thread_id: "w-review", task_id: "T-keyboard",
  checkpoint: checkpoint({ state: "acknowledged", acknowledged_at: acknowledgedAt, acknowledged_by: "progress" }),
});
const plainWorker = worker({ bot_id: "research", bot_name: "U4", role: "researcher", group: "waiting", status_label: "Waiting for U2", worker_thread_id: "w-research" });

describe("sessionCheckpointOf", () => {
  it("accepts requested and acknowledged records and never lets a pending request carry an ack", () => {
    expect(sessionCheckpointOf(checkpoint())).toEqual({ state: "requested", requested_at: requestedAt, episode: "possible_stall" });
    expect(sessionCheckpointOf({ ...checkpoint(), acknowledged_at: acknowledgedAt, acknowledged_by: "report" })).toEqual({
      state: "requested", requested_at: requestedAt, episode: "possible_stall",
    });
    expect(sessionCheckpointOf(checkpoint({ state: "acknowledged", acknowledged_at: acknowledgedAt, acknowledged_by: "report", note: "  Kept  " }))).toEqual({
      state: "acknowledged", requested_at: requestedAt, episode: "possible_stall", acknowledged_at: acknowledgedAt, acknowledged_by: "report", note: "Kept",
    });
  });

  it("treats missing or malformed records as Unknown (null)", () => {
    expect(sessionCheckpointOf(undefined)).toBeNull();
    expect(sessionCheckpointOf({})).toBeNull();
    expect(sessionCheckpointOf(checkpoint({ state: "requested", episode: undefined as unknown as SessionCheckpoint["episode"] }))).toBeNull();
    expect(sessionCheckpointOf({ state: "requested", requested_at: " ", episode: "possible_stall" })).toBeNull();
  });
});

describe("checkpoint worker copy", () => {
  it("shows requested time + No answer yet, and acknowledged at the recorded time only", () => {
    expect(checkpointWorkerLine(checkpoint())).toBe("Checkpoint requested at 10:56 · No answer yet");
    expect(checkpointWorkerLine(checkpoint({ state: "acknowledged", acknowledged_at: acknowledgedAt }))).toBe("Checkpoint acknowledged at 11:02");
    expect(checkpointWorkerLine(checkpoint({ state: "acknowledged" }))).toBe("Checkpoint acknowledged");
  });

  it("writes the worker detail with the episode, plain note and honest answer state", () => {
    expect(checkpointDetailLines(checkpoint({ episode: "stuck_quiet", note: "One line please." }), false)).toEqual([
      "Chief asked for a progress checkpoint at 10:56 (quiet worker).",
      "Chief note: One line please.",
      "No answer yet. Nothing was cancelled or stopped.",
    ]);
    expect(checkpointDetailLines(checkpoint(), true)).toEqual([
      "Chief asked for a progress checkpoint at 10:56 (possible stall).",
      "No answer yet. The worker is still running; nothing was cancelled or stopped.",
    ]);
    expect(checkpointDetailLines(checkpoint({ state: "acknowledged", acknowledged_at: acknowledgedAt, acknowledged_by: "progress" }), true)).toEqual([
      "Chief asked for a progress checkpoint at 10:56 (possible stall).",
      "Acknowledged at 11:02 by worker progress.",
    ]);
    expect(checkpointDetailLines(checkpoint({ state: "acknowledged", acknowledged_by: "report" }), false)).toEqual([
      "Chief asked for a progress checkpoint at 10:56 (possible stall).",
      "Acknowledged by worker report; time not reported.",
    ]);
  });
});

describe("checkpoint state on the worker rows", () => {
  it("shows requested and acknowledged lines, and the request note in the hovered worker detail without any cancel/stop control", () => {
    const rows = buildWorkerRows([requestedWorker, acknowledgedWorker, plainWorker], [], now);
    const onOpenBot = vi.fn();
    render(<WorkerSection rows={rows} onOpenBot={onOpenBot} />);
    const requested = screen.getByRole("button", { name: /U2 · Builder.*Checkpoint requested at 10:56 · No answer yet/ });
    const acknowledged = screen.getByRole("button", { name: /U3 · Reviewer.*Checkpoint acknowledged at 11:02/ });
    const plain = screen.getByRole("button", { name: /U4 · Researcher/ });
    expect(within(requested).getByText("Checkpoint requested at 10:56 · No answer yet")).toBeInTheDocument();
    expect(within(acknowledged).getByText("Checkpoint acknowledged at 11:02")).toBeInTheDocument();
    expect(within(plain).queryByText(/Checkpoint/)).toBeNull();
    // Only the three worker rows are buttons: no Stop/Cancel/checkpoint-action control exists.
    expect(screen.getAllByRole("button")).toHaveLength(3);

    fireEvent.click(requested);
    const detail = screen.getByRole("note", { name: "Details for U2 · Builder" });
    expect(within(detail).getByText("Chief asked for a progress checkpoint at 10:56 (possible stall).")).toBeInTheDocument();
    expect(within(detail).getByText("Chief note: Share what changed so far, no rush.")).toBeInTheDocument();
    expect(within(detail).getByText("No answer yet. The worker is still running; nothing was cancelled or stopped.")).toBeInTheDocument();
    expect(within(detail).queryByText(/Acknowledged/)).toBeNull();
    expect(requested).toHaveAttribute("aria-expanded", "true");

    // Moving away does not unmount the detail; another click switches the open disclosure.
    fireEvent.mouseLeave(requested);
    expect(screen.getByRole("note", { name: "Details for U2 · Builder" })).toBeInTheDocument();
    fireEvent.click(acknowledged);
    const ackDetail = screen.getByRole("note", { name: "Details for U3 · Reviewer" });
    expect(within(ackDetail).getByText("Acknowledged at 11:02 by worker progress.")).toBeInTheDocument();
    expect(within(ackDetail).queryByText(/No answer yet/)).toBeNull();
    expect(acknowledged).toHaveAttribute("aria-expanded", "true");
    expect(screen.queryByRole("button", { name: /Stop|Cancel/ })).toBeNull();
  });
});

describe("checkpoint notices", () => {
  const tasks: SessionTask[] = [{ id: "T-controls", title: "Shared controls" } as SessionTask];
  const view = { workers: [requestedWorker, acknowledgedWorker], shared_tasks: tasks };
  const notice = (over: Partial<SessionNotice> & { checkpoint?: SessionCheckpoint }): SessionNotice => ({
    code: "checkpoint_requested", tone: "warning", reason: "Checkpoint requested; no answer yet. Work continues and was not cancelled.",
    task_id: "T-controls", attempt_id: "T-controls", bot_id: "build", worker_thread_id: "w-build", ...over,
  }) as SessionNotice;

  it("names the requested and acknowledged times on the notice rows, with no fabricated ack", () => {
    const requested = noticeCopyOf(notice({ checkpoint: checkpoint() }), view);
    expect(requested.title).toBe("Checkpoint requested · U2 · Builder · Shared controls");
    expect(requested.body).toBe("Checkpoint requested at 10:56 · No answer yet. Work continues and was not cancelled.");
    expect(requested.body).not.toMatch(/acknowledged/i);
    const acknowledged = noticeCopyOf(notice({
      code: "checkpoint_acknowledged", tone: "neutral", reason: "Checkpoint acknowledged. Work continues.",
      bot_id: "review", worker_thread_id: "w-review", checkpoint: checkpoint({ state: "acknowledged", acknowledged_at: acknowledgedAt, acknowledged_by: "progress" }),
    }), view);
    expect(acknowledged.title).toBe("Checkpoint acknowledged · U3 · Reviewer · Shared controls");
    expect(acknowledged.body).toBe("Checkpoint acknowledged at 11:02 · Work continues.");
  });

  it("falls back to the service reason when a checkpoint row is malformed, never inventing a time", () => {
    const requested = noticeCopyOf(notice({ checkpoint: undefined }), view);
    expect(requested.body).toBe("Checkpoint requested; no answer yet. Work continues and was not cancelled.");
    expect(requested.body).not.toMatch(/\d\d:\d\d/);
    const acknowledged = noticeCopyOf(notice({
      code: "checkpoint_acknowledged", tone: "neutral", reason: "Checkpoint acknowledged. Work continues.",
      checkpoint: { state: "requested", requested_at: "not-a-date", episode: "possible_stall" },
    }), view);
    expect(acknowledged.body).toBe("Checkpoint acknowledged. Work continues.");
    expect(acknowledged.body).not.toMatch(/\d\d:\d\d/);
  });

  it("renders both notice rows with only the conversation link and no stop/cancel control", () => {
    const onOpenBot = vi.fn();
    render(<NoticeSection notices={[
      noticeCopyOf(notice({ checkpoint: checkpoint() }), view),
      noticeCopyOf(notice({
        code: "checkpoint_acknowledged", tone: "neutral", reason: "Checkpoint acknowledged. Work continues.",
        bot_id: "review", worker_thread_id: "w-review", checkpoint: checkpoint({ state: "acknowledged", acknowledged_at: acknowledgedAt, acknowledged_by: "progress" }),
      }), view),
    ]} onOpenBot={onOpenBot} />);
    expect(screen.getByText("Checkpoint requested at 10:56 · No answer yet. Work continues and was not cancelled.")).toBeInTheDocument();
    expect(screen.getByText("Checkpoint acknowledged at 11:02 · Work continues.")).toBeInTheDocument();
    const buttons = screen.getAllByRole("button");
    expect(buttons.map((button) => button.textContent)).toEqual(["Open conversation", "Open conversation"]);
    fireEvent.click(buttons[0]!);
    expect(onOpenBot).toHaveBeenCalledWith("build");
  });
});
