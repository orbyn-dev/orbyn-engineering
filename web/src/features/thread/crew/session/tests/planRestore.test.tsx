import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { createMockApi } from "../../../../../../mock/api.ts";
import { RecoverySection } from "../NoticeSection";
import { WorkerSection } from "../WorkerSection";
import { buildTaskRows, buildWorkerRows, type WorkerRow } from "../sessionRows";
import { noticeCopyOf, planRecoveryDetailLines, planRecoveryRowLine, recoveryRowsOf, threadHeldByTask } from "../sessionNotices";
import { sessionPlanRecoveryOf } from "../sessionTypes";

const session = (api: ReturnType<typeof createMockApi>, thread: string): ThreadSessionView =>
  api.handle("GET", "/api/crew/threads/" + thread + "/session").body as ThreadSessionView;

describe("F5 worker plan restore-once rendering", () => {
  it("parses only valid plan_recovery rows and never invents missing fields", () => {
    expect(sessionPlanRecoveryOf(undefined)).toBeNull();
    expect(sessionPlanRecoveryOf({ plan_recovery: { state: "guessed", episode: "x", note: "n" } })).toBeNull();
    expect(sessionPlanRecoveryOf({ plan_recovery: { state: "restored", episode: "compaction:4", note: "n", restored_at: "2026-12-16T10:42:00Z", item_count: 8, unfinished: 5 } }))
      .toMatchObject({ state: "restored", episode: "compaction:4", item_count: 8, unfinished: 5 });
  });

  it("shows requested, restored and unavailable honestly on worker rows and detail (no page action)", async () => {
    const api = createMockApi({ stepMs: 0 });
    api.reset("crew-goals");
    const view = session(api, "t-done");
    const rows = buildWorkerRows(view.workers, view.shared_tasks, Date.now());
    const restored = rows.find((row) => row.planRecovery?.state === "restored")!;
    const awaiting = rows.find((row) => row.planRecovery?.state === "awaiting")!;
    expect(restored.planRecovery).toMatchObject({ state: "restored", item_count: 8, unfinished: 5 });
    expect(awaiting.planRecovery).toMatchObject({ state: "awaiting" });
    expect(planRecoveryRowLine(restored.planRecovery!)).toBe("Plan restored at 10:42 · 8 items · 5 unfinished");
    expect(planRecoveryRowLine(awaiting.planRecovery!)).toBe("Plan restore requested at 10:38 · applied once at the start of the next run");
    expect(planRecoveryDetailLines(restored.planRecovery!)[0]).toContain("from the worker's own last recorded pre-compaction plan, once");
    expect(planRecoveryDetailLines(awaiting.planRecovery!).join(" ")).toContain("no other worker's plan or the Chief's checklist is used");

    const { unmount } = render(<WorkerSection rows={rows} onOpenBot={() => {}} />);
    expect(screen.getByText("Plan restored at 10:42 · 8 items · 5 unfinished")).toBeInTheDocument();
    expect(screen.getByText("Plan restore requested at 10:38 · applied once at the start of the next run")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Builder · .*Plan restored at 10:42/ }));
    expect(screen.getByRole("note", { name: "Details for Builder" })).toHaveTextContent("Recorded data only: no plan is invented and the Chief's checklist is never substituted.");
    expect(screen.queryByRole("button", { name: /^Restore/ })).not.toBeInTheDocument();
    unmount();

    api.reset("crew");
    const interrupted = session(api, "t-interrupted");
    const interruptedRows = buildWorkerRows(interrupted.workers, interrupted.shared_tasks, Date.now());
    const unavailable = interruptedRows.find((row) => row.planRecovery?.state === "unavailable")!;
    expect(planRecoveryRowLine(unavailable.planRecovery!)).toBe("Plan restore unavailable · no pre-compaction plan recorded");
    expect(planRecoveryDetailLines(unavailable.planRecovery!).join(" ")).toContain("no pre-compaction plan snapshot is recorded");
  });

  it("maps the four restore notices with the action hint and honest once-only copy", () => {
    const api = createMockApi({ stepMs: 0 });
    api.reset("crew-goals");
    const view = session(api, "t-done");
    const copy = (code: string) => {
      const notice = view.notices.find((entry) => entry.code === code)!;
      return noticeCopyOf(notice, view);
    };
    const lost = copy("worker_plan_lost");
    expect(lost.title).toBe("Plan lost after compaction · Builder · Trace how the event log resumes after reload");
    expect(lost.body).toContain("Ask the worker to call crew_restore_plan once before dependent writes; only its own recorded pre-compaction plan can be restored.");
    expect(lost.body).toContain("Only a confirmed loss is reported");
    const requested = copy("worker_plan_restore_requested");
    expect(requested.title).toBe("Plan restore requested · Builder · Trace how the event log resumes after reload");
    expect(requested.body).toContain("The request is held until the worker's next run; no page action is needed.");
    const restored = copy("worker_plan_restored");
    expect(restored.title).toBe("Plan restored once · Builder · Trace replay from the last recorded event");
    expect(restored.body).toContain("Only the worker's own recorded pre-compaction plan is restored, once.");
    expect(restored.body).not.toContain("restored twice");

    api.reset("crew");
    const interrupted = session(api, "t-interrupted");
    const unavailable = noticeCopyOf(interrupted.notices.find((entry) => entry.code === "worker_plan_unavailable")!, interrupted);
    expect(unavailable.title).toBe("Plan restore unavailable · Builder · Inspect the crash and the last recorded audit row");
    expect(unavailable.body).toContain("Nothing is invented and the Chief's checklist is not substituted.");
    expect(unavailable.body).toContain("No page action can restore a plan that was never recorded.");
  });
});

describe("W3 crash-loop held state rendering", () => {
  it("serves the exact held reason on the existing task_needs_person kind and renders needs_person recovery with manual resume", () => {
    const api = createMockApi({ stepMs: 0 });
    api.reset("crew-crash-loop");
    const needs = api.handle("GET", "/api/crew/needs-you").body as { items: Array<{ kind: string; id: string; reason?: string; thread_id?: string }>; count: number };
    expect(needs.items).toHaveLength(1);
    expect(needs.items[0]).toMatchObject({
      kind: "task_needs_person", id: "inspect-crash", thread_id: "t-interrupted",
      reason: "Automatic resume paused after 2 interruptions. Last durable progress: 12 of 20 audit rows written (2 attempts). Resume is manual.",
    });

    const view = session(api, "t-interrupted");
    expect(threadHeldByTask(view)).toBe(true);
    const held = view.shared_tasks.find((task) => task.id === "inspect-crash")!;
    expect(held.state).toBe("needs_person");
    expect(buildTaskRows(view.shared_tasks).find((row) => row.task.id === "inspect-crash")).toMatchObject({
      meta: "Needs person", detail: "Automatic resume paused · Builder · Resume is manual",
    });
    const rows = recoveryRowsOf(view);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      crashLoop: true, name: "Builder", status: "Needs person · automatic resume paused",
      lastProgress: "12 of 20 audit rows written",
    });
    const workerRows: WorkerRow[] = buildWorkerRows(view.workers, view.shared_tasks, Date.now());
    expect(workerRows[0]?.group).toBe("attention");
    expect(workerRows[0]?.activity).toBe("Needs person · automatic resume paused");

    render(<RecoverySection rows={rows} goalState={null} onOpenBot={() => {}} />);
    expect(screen.getByRole("group", { name: "Recovery" })).toHaveTextContent("Automatic resume paused after repeated interruptions. Resume is manual: the lead or Chief resumes the same attempt, and nothing resumes on its own.");
    expect(screen.getByRole("group", { name: "Recovery" })).toHaveTextContent("last durable progress: 12 of 20 audit rows written");
    expect(screen.queryAllByRole("button", { name: /resume/i })).toHaveLength(0);
  });

  it("renders 'last activity not recorded' when a recovery row has no lastActivity", () => {
    render(
      <RecoverySection
        rows={[{ botId: "b1", workerThreadId: null, name: "Builder", status: "Interrupted", taskTitle: "Audit", lastProgress: null, lastActivity: null, crashLoop: true }]}
        goalState={null}
        onOpenBot={() => {}}
      />,
    );
    const recovery = screen.getByRole("group", { name: "Recovery" });
    expect(recovery).toHaveTextContent("last durable progress: not recorded · last activity not recorded");
    expect(recovery).not.toHaveTextContent("last activity Unknown");
  });
});
