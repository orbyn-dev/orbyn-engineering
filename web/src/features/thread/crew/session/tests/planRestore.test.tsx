import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Thread } from "../../../../../api/types";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { createMockApi } from "../../../../../../mock/api.ts";
import { useConnection } from "../../../../../product/state/connection";
import { SESSION_TAB, useUi } from "../../../../../product/state/ui";
import { installMockFetch } from "../../../../../test-support";
import { ComposerBannersStack } from "../../../composer/view/ComposerBannersStack";
import { resetThreadSessionStoreForTests } from "../../../session-plan/threadSessionStore";
import { SessionPanel } from "../SessionPanel";
import { RecoverySection } from "../NoticeSection";
import { WorkerSection } from "../WorkerSection";
import { buildTaskRows, buildWorkerRows, type WorkerRow } from "../sessionRows";
import { heldTaskOf, noticeCopyOf, planRecoveryDetailLines, planRecoveryRowLine, recoveryRowsOf, threadHeldByTask, useSessionTaskFocus } from "../sessionNotices";
import { sessionPlanRecoveryOf } from "../sessionTypes";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  resetThreadSessionStoreForTests();
  useSessionTaskFocus.getState().clear();
  useConnection.setState({ crewPreview: false });
});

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

  it("wires Inspect held task in ComposerBannersStack to open SESSION_TAB and expand the held task in SessionPanel", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.reset("crew-crash-loop");
    useConnection.setState({ crewPreview: true });
    useUi.setState({ panelTab: null, panelOpen: false });
    const thread = { id: "t-interrupted", project_id: "p-app", title: "Backfill", engine: "claude", model: "claude-opus-5-5", cwd: "/w", scratch: false, active_run: null, last_run_state: "interrupted", created_at: "", updated_at: "" } as unknown as Thread;
    const queued = [{ id: "q-held-interrupted", thread_id: "t-interrupted", prompt: "Backfill the missing audit rows after the crash.", attachment_ids: [], held: true, created_at: "" }];

    render(
      <ComposerBannersStack
        thread={thread}
        engine={{ id: "claude", name: "Claude", installed: true, capabilities: {} } as unknown as EngineStatus}
        error={null}
        busy={false}
        canSteer={false}
        runId={null}
        stoppedRun={null}
        queued={queued}
        side={false}
        stashes={[]}
        stashOpen={false}
        limitsOpen={false}
        hostLine={null}
        gateCards={null}
        crewSetupBanner={null}
        onReloadQueue={vi.fn()}
        onQueueSaved={vi.fn()}
        onQueueReordered={vi.fn()}
        onQueueClose={vi.fn()}
        steeringQueue={false}
        isSteeringQueue={() => false}
        acquireSteerQueue={() => null}
        onEditingQueueChange={vi.fn()}
        onReorderingQueueChange={vi.fn()}
        onCloseLimits={vi.fn()}
        onRestoreStash={vi.fn()}
        onDeleteStash={vi.fn()}
        onCloseStash={vi.fn()}
      />,
    );

    const inspectBtn = await screen.findByRole("button", { name: "Inspect held task" });
    expect(screen.queryByRole("button", { name: "Resume" })).not.toBeInTheDocument();
    await user.click(inspectBtn);

    expect(useUi.getState().panelTab).toBe(SESSION_TAB);
    expect(useUi.getState().panelOpen).toBe(true);
    expect(heldTaskOf(mock.handle("GET", "/api/crew/threads/t-interrupted/session").body as ThreadSessionView)?.id).toBe("inspect-crash");
    expect(useSessionTaskFocus.getState().target).toMatchObject({ threadId: "t-interrupted", taskId: "inspect-crash" });

    render(<SessionPanel thread={thread} goal={null} />);
    await waitFor(() => {
      const taskRow = document.querySelector('[data-task-id="inspect-crash"] button.crew-sp-row');
      expect(taskRow).toHaveAttribute("aria-expanded", "true");
      expect(taskRow).toHaveFocus();
    });
  });

  it("UX-553: focuses the revealed held task after delayed load, respects deliberate focus moves, and handles absent tasks", async () => {
    const mock = installMockFetch();
    mock.reset("crew-crash-loop");
    useConnection.setState({ crewPreview: true });
    const thread = { id: "t-interrupted", project_id: "p-app", title: "Backfill", engine: "claude", model: "claude-opus-5-5", cwd: "/w", scratch: false, active_run: null, last_run_state: "interrupted", created_at: "", updated_at: "" } as unknown as Thread;
    const freshView = mock.handle("GET", "/api/crew/threads/t-interrupted/session").body as ThreadSessionView;
    const absentView: ThreadSessionView = { ...freshView, shared_tasks: freshView.shared_tasks.filter((task) => task.id !== "inspect-crash") };

    // 1. Delayed load with deliberate focus move preserves the user's new focus.
    let resolveDelayed: ((response: Response) => void) | null = null;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).includes("/api/crew/threads/t-interrupted/session")) {
        return new Promise<Response>((res) => { resolveDelayed = res; });
      }
      return baseFetch(input, init);
    }));

    const trigger = document.createElement("button");
    trigger.textContent = "Inspect held task";
    const other = document.createElement("button");
    other.textContent = "Other control";
    document.body.append(trigger, other);
    try {
      trigger.focus();
      useSessionTaskFocus.getState().focus(thread.id, "inspect-crash", trigger);
      const view = render(<SessionPanel thread={thread} goal={null} />);
      await waitFor(() => expect(resolveDelayed).not.toBeNull());
      other.focus();
      expect(other).toHaveFocus();
      resolveDelayed!(new Response(JSON.stringify(freshView), { status: 200, headers: { "Content-Type": "application/json" } }));
      await waitFor(() => {
        const taskRow = document.querySelector('[data-task-id="inspect-crash"] button.crew-sp-row');
        expect(taskRow).toHaveAttribute("aria-expanded", "true");
      });
      expect(other).toHaveFocus();
      view.unmount();

      // 2. Absent task clears pending focus cleanly without stealing focus.
      vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        if (String(input).includes("/api/crew/threads/t-interrupted/session")) {
          return Promise.resolve(new Response(JSON.stringify(absentView), { status: 200, headers: { "Content-Type": "application/json" } }));
        }
        return baseFetch(input, init);
      }));
      trigger.focus();
      useSessionTaskFocus.getState().focus(thread.id, "inspect-crash", trigger);
      const absentRender = render(<SessionPanel thread={thread} goal={null} />);
      await waitFor(() => expect(useSessionTaskFocus.getState().target).toBeNull());
      expect(document.querySelector('[data-task-id="inspect-crash"]')).toBeNull();
      expect(trigger).toHaveFocus();
      absentRender.unmount();
    } finally {
      trigger.remove();
      other.remove();
    }
  });

  it("refreshes an already-mounted SessionPanel with a stale view when pendingTaskFocus arrives and expands the newly loaded held task", async () => {
    const mock = installMockFetch();
    mock.reset("crew");
    useConnection.setState({ crewPreview: true });
    const thread = { id: "t-interrupted", project_id: "p-app", title: "Backfill", engine: "claude", model: "claude-opus-5-5", cwd: "/w", scratch: false, active_run: null, last_run_state: "interrupted", created_at: "", updated_at: "" } as unknown as Thread;

    const staleView = mock.handle("GET", "/api/crew/threads/t-interrupted/session").body as ThreadSessionView;
    const staleWithoutTarget: ThreadSessionView = {
      ...staleView,
      shared_tasks: staleView.shared_tasks.filter((task) => task.id !== "inspect-crash"),
    };
    mock.reset("crew-crash-loop");
    const freshView = mock.handle("GET", "/api/crew/threads/t-interrupted/session").body as ThreadSessionView;

    let sessionCalls = 0;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/crew/threads/t-interrupted/session")) {
        sessionCalls += 1;
        return new Response(JSON.stringify(sessionCalls === 1 ? staleWithoutTarget : freshView), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return baseFetch(input, init);
    }));

    render(<SessionPanel thread={thread} goal={null} />);
    await waitFor(() => expect(sessionCalls).toBe(1));
    expect(document.querySelector('[data-task-id="inspect-crash"]')).toBeNull();

    useSessionTaskFocus.getState().focus(thread.id, "inspect-crash");
    await waitFor(() => expect(sessionCalls).toBe(2));
    await waitFor(() => {
      const taskRow = document.querySelector('[data-task-id="inspect-crash"] button.crew-sp-row');
      expect(taskRow).toHaveAttribute("aria-expanded", "true");
    });
    expect(useSessionTaskFocus.getState().target).toBeNull();
  });
});
