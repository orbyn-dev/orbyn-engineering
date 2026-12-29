import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { installMockFetch } from "../../../../../test-support";
import { MonitoringRecordSection, WakeSuppressedSection } from "../NoticeSection";
import { SessionPanel } from "../SessionPanel";
import { sessionMonitoringOf, sessionWakeSuppressedOf, type SessionMonitoringRecord } from "../sessionTypes";

const thread: Thread = {
  id: "t-done", project_id: "p-app", title: "Explain how the event log resumes", engine: "claude", model: null,
  cwd: "/fixture", worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: "completed",
  created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T10:00:00Z",
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null, position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised" },
};
const record = (over: Partial<SessionMonitoringRecord> = {}): SessionMonitoringRecord => ({
  at: new Date(2026, 11, 16, 10, 40, 0).toISOString(),
  delivered: [{ code: "stuck_quiet", title: "Quiet worker · Builder · Report the resume behaviour", reason: "No meaningful result, changed artifact or check progress for 6 min.", observed_at: new Date(2026, 11, 16, 10, 40, 0).toISOString() }],
  cleared: [{ code: "verification_unknown", title: "Completed · Verification unknown · Trace how the event log resumes after reload" }],
  active_count: 0, no_side_effects: true,
  note: "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; a monitoring notice never starts work beyond the wake that already happened. Recorded delivery does not prove the model used or acted on it.",
  ...over,
});

beforeEach(() => {
  useConnection.setState({ crewPreview: true, offline: false, serviceDown: false, remote: false });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("sessionMonitoringOf", () => {
  it("keeps valid records/entries with their optional fields and drops malformed rows", () => {
    expect(sessionMonitoringOf(undefined)).toEqual([]);
    expect(sessionMonitoringOf("no")).toEqual([]);
    const parsed = sessionMonitoringOf([{
      at: "2026-12-16T10:40:00Z",
      delivered: [
        { code: "stuck_quiet", title: "Quiet worker", reason: "No progress.", observed_at: "2026-12-16T10:40:00Z" },
        { code: "", title: "skip" },
      ],
      cleared: [{ code: "verification_unknown", title: "Completed · Verification unknown" }, { code: "x" }],
      active_count: 1, no_side_effects: true, note: "  A note.  ",
    }, { at: "", delivered: [] }, null]);
    expect(parsed).toHaveLength(1);
    expect(parsed[0]).toMatchObject({ at: "2026-12-16T10:40:00Z", active_count: 1, no_side_effects: true, note: "A note." });
    expect(parsed[0]!.delivered).toEqual([{ code: "stuck_quiet", title: "Quiet worker", reason: "No progress.", observed_at: "2026-12-16T10:40:00Z" }]);
    expect(parsed[0]!.cleared).toEqual([{ code: "verification_unknown", title: "Completed · Verification unknown" }]);
  });

  it("applies W5 read-model caps: 20 records, 8 delivered, 32 cleared", () => {
    const many = Array.from({ length: 25 }, (_, index) => record({
      at: "2026-12-16T10:" + String(index).padStart(2, "0") + ":00Z",
      delivered: Array.from({ length: 10 }, (__, at) => ({ code: "c", title: "t" + at })),
      cleared: Array.from({ length: 40 }, (__, at) => ({ code: "c", title: "c" + at })),
    }));
    const parsed = sessionMonitoringOf(many);
    expect(parsed).toHaveLength(20);
    expect(parsed[0]!.delivered).toHaveLength(8);
    expect(parsed[0]!.cleared).toHaveLength(32);
  });
});

describe("Monitoring record copy", () => {
  it("renders delivered/cleared rows and the record note without over-claiming", () => {
    render(<MonitoringRecordSection records={[record()]} />);
    expect(screen.getByText("Monitoring notice delivered to Chief · Quiet worker · Builder · Report the resume behaviour")).toBeInTheDocument();
    expect(screen.getByText("No meaningful result, changed artifact or check progress for 6 min. Delivered to the Chief's run context at 10:40 as data. Nothing was cancelled, stopped or retried; no auto-cancel.")).toBeInTheDocument();
    expect(screen.getByText("Monitoring notice cleared · Completed · Verification unknown · Trace how the event log resumes after reload")).toBeInTheDocument();
    expect(screen.getByText("No longer active; Orbyn did not cancel, stop or retry anything. It resolved on its own or through the worker's progress.")).toBeInTheDocument();
    expect(screen.getByText("Delivered")).toBeInTheDocument();
    expect(screen.getByText("Cleared")).toBeInTheDocument();
    expect(screen.getByText(/does not prove the model used or acted on it/)).toBeInTheDocument();
  });

  it("does not claim no side effects when the record does not say so", () => {
    render(<MonitoringRecordSection records={[record({ no_side_effects: false })]} />);
    expect(screen.getByText("No meaningful result, changed artifact or check progress for 6 min. Delivered to the Chief's run context at 10:40 as data.")).toBeInTheDocument();
    expect(screen.getByText("No longer active.")).toBeInTheDocument();
    const list = screen.getByRole("list", { name: "Monitoring record" });
    expect(within(list).queryByText(/Nothing was cancelled/)).toBeNull();
  });
});

describe("Chief-thread SessionPanel monitoring record", () => {
  it("shows the Monitoring record section and the monitoring source row on the crew-goals Chief thread", async () => {
    installMockFetch().reset("crew-goals");
    render(<SessionPanel thread={thread} goal={null} />);
    const heading = await screen.findByText("Monitoring record");
    const section = heading.closest("section") as HTMLElement;
    expect(within(section).getByText(/Quiet worker · Builder · Report the resume behaviour/)).toBeInTheDocument();
    expect(within(section).getByText(/Trace how the event log resumes after reload/)).toBeInTheDocument();
    expect(within(section).getByText(/Delivered to the Chief's run context as data/)).toBeInTheDocument();
    expect(screen.getByText("Chief monitoring notices")).toBeInTheDocument();
    expect(screen.getByText(/Orbyn monitoring/)).toBeInTheDocument();
    expect(screen.getByText(/1 item\b/)).toBeInTheDocument();
    expect(screen.queryByText(/1 items/)).toBeNull();
    expect(screen.getAllByText(/does not prove the model used or acted on it/).length).toBeGreaterThan(0);
  });

  it("UX-181: places Monitoring record adjacent to Monitoring notices outside Details with jump and return focus", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url === "/api/crew/threads/t-done/session") {
        return new Response(JSON.stringify({
          thread_id: "t-done", project_id: "p-app", generated_at: "2026-12-16T10:42:00Z",
          environment: { project_name: "Atlas", trusted: true, branch: "main", goal_state: "paused" },
          workers: [{ bot_id: "u2", bot_name: "Builder", role: "build", group: "running", status_label: "Working", queue_depth: 0, source: "channel" }],
          shared_tasks: [], background_jobs: [],
          notices: [{ code: "stuck_quiet", tone: "warning", reason: "Quiet for 6 min.", bot_id: "u2" }],
          monitoring: [record()],
          deliverables: [],
        }), { status: 200 });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    }));

    render(<SessionPanel thread={thread} goal={null} />);
    const notices = await screen.findByRole("region", { name: "Monitoring notices" });
    const monitoringRecord = screen.getByRole("region", { name: "Monitoring record" });
    const recovery = screen.getByRole("group", { name: "Recovery" });
    const deliverables = screen.getByRole("region", { name: "Deliverables" });
    const details = document.querySelector("details.crew-sp-details");

    expect(monitoringRecord.closest("details")).toBeNull();
    expect(details).not.toHaveAttribute("open");
    expect(notices.compareDocumentPosition(monitoringRecord) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(monitoringRecord.compareDocumentPosition(recovery) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(recovery.compareDocumentPosition(deliverables) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const viewRecordBtn = within(notices).getByRole("button", { name: "View record" });
    await user.click(viewRecordBtn);
    const backBtn = within(monitoringRecord).getByRole("button", { name: "Back to notices" });
    expect(backBtn).toHaveFocus();
    await user.click(backBtn);
    expect(viewRecordBtn).toHaveFocus();
  });
});

describe("sessionWakeSuppressedOf and WakeSuppressedSection", () => {
  const skip = { at: "2026-12-16T10:40:00Z", edge: "ci_recheck", reason: "redundant_unchanged", recheck: 1, next_check_secs: 60, useful_work: true, authority_recheck: true };
  it("keeps valid closed records, applies the cap and drops malformed rows", () => {
    expect(sessionWakeSuppressedOf(undefined)).toEqual([]);
    expect(sessionWakeSuppressedOf([skip, { ...skip, recheck: 3 }, { ...skip, edge: "idle_goal" }, null])).toEqual([skip]);
    expect(sessionWakeSuppressedOf(Array.from({ length: 25 }, () => skip))).toHaveLength(20);
  });
  it("renders the closed diagnostic row without claiming work was cancelled", () => {
    render(<WakeSuppressedSection records={[skip]} />);
    expect(screen.getByText(/CI recheck wake skipped/)).toBeInTheDocument();
    expect(screen.getByText(/Recheck 1 · redundant state · next check in 60 s/)).toBeInTheDocument();
    expect(screen.getByText(/No wake was consumed/)).toBeInTheDocument();
  });
});
