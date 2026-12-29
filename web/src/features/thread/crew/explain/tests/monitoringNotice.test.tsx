import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { WireThreadEvent } from "../../../../../api/types";
import { contextEvidenceOf } from "../contextEvidence";
import { timelineOf } from "../evidenceModel";
import { ExplainPanel } from "../ExplainPanel";
import { isEvidenceEvent } from "../../useBotSessionTranscript";
import { createMockApi } from "../../../../../../mock/api";

const at = new Date(2026, 11, 16, 10, 40, 0).toISOString();
const events: WireThreadEvent[] = [
  {
    seq: 1, thread_id: "t-done", run_id: "r-done", ts: at,
    event: {
      type: "CUSTOM", name: "context.injection",
      value: {
        schema: 1, at, attempt: "r-done", engine: "claude", context_sent: true, after_compaction: false,
        instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
        sources: [{
          kind: "monitoring", name: "chief_monitoring_notices", origin: "orbyn", version: "a".repeat(64), bytes: 123, count: 1,
          evidence: "included_by_orbyn", included: true,
          note: "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; recorded delivery does not prove the model used it.",
        }],
      },
    },
  },
  {
    seq: 2, thread_id: "t-done", run_id: "r-done", ts: at,
    event: {
      type: "CUSTOM", name: "crew.monitoring",
      value: {
        schema: 1, at, block_digest: "a".repeat(64), block_bytes: 123,
        delivered: [{
          key: "monitor:stuck_quiet:build:resume-report", code: "stuck_quiet", title: "Quiet worker · Builder · Report the resume behaviour",
          reason: "No meaningful result, changed artifact or check progress for 6 min.", tone: "warning",
          task_id: "resume-report", attempt_id: "resume-report", bot_id: "build", worker_thread_id: "w-resume-report", observed_at: at,
        }],
        cleared: [{ key: "monitor:verification_unknown:build:resume-trace", code: "verification_unknown", title: "Completed · Verification unknown · Trace how the event log resumes after reload" }],
        active: [], count: 1, cleared_count: 1, active_count: 0, no_side_effects: true,
        note: "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; a monitoring notice never starts work beyond the wake that already happened. Recorded delivery does not prove the model used or acted on it.",
      },
    },
  },
];

describe("Chief monitoring notice record in Explain", () => {
  it("renders one delivered row and one cleared row on the Timeline with honest no-side-effect copy", () => {
    const rows = timelineOf(events, [], []).filter((row) => row.label.startsWith("Monitoring notice"));
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ label: "Monitoring notice delivered to Chief · Quiet worker · Builder · Report the resume behaviour", tone: "attention" });
    expect(rows[0]!.detail).toBe("No meaningful result, changed artifact or check progress for 6 min. Delivered to the Chief's run context at 10:40 as data. Nothing was cancelled, stopped or retried; no auto-cancel.");
    expect(rows[1]).toMatchObject({ label: "Monitoring notice cleared · Completed · Verification unknown · Trace how the event log resumes after reload", tone: "neutral" });
    expect(rows[1]!.detail).toBe("No longer active; Orbyn did not cancel, stop or retry anything. It resolved on its own or through the worker's progress.");
  });

  it("ignores a malformed monitoring record rather than guessing fields", () => {
    const malformed: WireThreadEvent[] = [{ ...events[1]!, event: { type: "CUSTOM", name: "crew.monitoring", value: { schema: 2, delivered: [{ title: "Unsafe" }] } } }];
    expect(timelineOf(malformed, [], []).filter((row) => row.label.startsWith("Monitoring notice"))).toEqual([]);
  });

  it("maps the context.injection monitoring source to a Chief monitoring notices row without claiming use", () => {
    const context = contextEvidenceOf(events);
    const row = context.rows.find((source) => source.kind === "monitoring")!;
    expect(row).toMatchObject({ name: "Chief monitoring notices", origin: "Orbyn monitoring", count: 1, included: true, kind: "monitoring" });
    expect(row.detail).toContain("Nothing was cancelled, stopped, restarted or retried");
    expect(row.detail).toContain("does not prove the model used");
  });

  it("shows the record in Explain: delivered/cleared rows on Timeline and the source row on Context", async () => {
    const user = userEvent.setup();
    render(<ExplainPanel botName="U2 · Builder" items={[]} evidenceEvents={events} entries={[]} live={false} cancelled={false} trusted workerThreadId={null} sessionContext={null} questions={null} />);
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Timeline" }));
    expect(screen.getByText("10:40 · Monitoring notice delivered to Chief · Quiet worker · Builder · Report the resume behaviour")).toBeInTheDocument();
    expect(screen.getByText(/Delivered to the Chief's run context at 10:40 as data/)).toBeInTheDocument();
    expect(screen.getByText("10:40 · Monitoring notice cleared · Completed · Verification unknown · Trace how the event log resumes after reload")).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Context" }));
    expect(screen.getByText("Chief monitoring notices")).toBeInTheDocument();
    expect(screen.getByText(/Orbyn monitoring/)).toBeInTheDocument();
    expect(screen.getByText(/1 item\b/)).toBeInTheDocument();
    expect(screen.queryByText(/1 items/)).toBeNull();
    expect(screen.getAllByText(/Delivered to the Chief's run context as data/).length).toBeGreaterThan(0);
  });

  it("UX-183: singularizes 1 item while preserving 0 and plural counts in Context source metadata", async () => {
    const withCounts = (count: number): WireThreadEvent[] => [{
      seq: 1, thread_id: "t-done", run_id: "r-done", ts: at,
      event: {
        type: "CUSTOM", name: "context.injection",
        value: {
          schema: 1, at, attempt: "r-done", engine: "claude", context_sent: true, after_compaction: false,
          instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
          sources: [{ kind: "monitoring", name: "chief_monitoring_notices", origin: "orbyn", bytes: 42, count, evidence: "included_by_orbyn", included: true }],
        },
      },
    }];
    const user = userEvent.setup();
    for (const [count, expected] of [[0, "0 items"], [1, "1 item"], [3, "3 items"]] as const) {
      const view = render(<ExplainPanel botName="U2 · Builder" items={[]} evidenceEvents={withCounts(count)} entries={[]} live={false} cancelled={false} trusted workerThreadId={null} sessionContext={null} questions={null} />);
      await user.click(screen.getByRole("button", { name: /Explain execution/ }));
      await user.click(screen.getByRole("tab", { name: "Context" }));
      expect(screen.getByText(new RegExp(`· ${expected} ·`))).toBeInTheDocument();
      view.unmount();
    }
  });
});

describe("skipped CI recheck wake record in Explain", () => {
  it("renders one closed-code row and ignores malformed or unexpected fields", () => {
    const skip: WireThreadEvent = {
      seq: 3, thread_id: "t-done", run_id: null, ts: at,
      event: { type: "CUSTOM", name: "crew.wake_suppressed", value: { schema: 1, edge: "ci_recheck", reason: "redundant_unchanged", recheck: 1, next_check_secs: 60, useful_work: true, authority_recheck: true, at } },
    };
    const rows = timelineOf([skip], [], []);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ label: "CI recheck wake skipped", tone: "neutral" });
    expect(rows[0]!.detail).toBe("Recheck 1 · redundant state · next check in 60 s · useful work active · authority rechecked");
    const malformed: WireThreadEvent[] = [
      { ...skip, event: { type: "CUSTOM", name: "crew.wake_suppressed", value: { schema: 2, edge: "ci_recheck" } } },
      { ...skip, event: { type: "CUSTOM", name: "crew.wake_suppressed", value: { schema: 1, edge: "idle_goal", reason: "redundant_unchanged", recheck: 1, next_check_secs: 60, useful_work: true, authority_recheck: true, at } } },
    ];
    expect(timelineOf(malformed, [], [])).toEqual([]);
    expect(isEvidenceEvent(skip)).toBe(true);
  });
});

it("mock crew-wake-suppression feeds the session record and event log", () => {
  const api = createMockApi({ stepMs: 0 });
  api.reset("crew-wake-suppression");
  const view = api.handle("GET", "/api/crew/threads/t-done/session").body as {
    wake_suppressed?: Array<Record<string, unknown>>;
    monitoring?: unknown[];
  };
  expect(view.wake_suppressed).toEqual([{
    at: new Date(2026, 11, 16, 10, 41, 0).toISOString(), edge: "ci_recheck", reason: "redundant_unchanged",
    recheck: 1, next_check_secs: 60, useful_work: true, authority_recheck: true,
  }]);
  expect(view.monitoring).toHaveLength(1);
  expect(api.events("t-done", 0).some(
    (wire) => wire.event.type === "CUSTOM" && wire.event.name === "crew.wake_suppressed",
  )).toBe(true);
  api.reset("crew-goals");
  expect((api.handle("GET", "/api/crew/threads/t-done/session").body as {
    wake_suppressed?: unknown;
  }).wake_suppressed ?? null).toBeNull();
});

