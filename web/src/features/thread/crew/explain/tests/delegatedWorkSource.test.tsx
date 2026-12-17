import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { WireThreadEvent } from "../../../../../api/types";
import type { SessionContext } from "../../../../../generated/SessionContext";
import { ContextEvidenceView } from "../ContextEvidenceView";
import { contextEvidenceFromSession, contextEvidenceOf } from "../contextEvidence";

const AT = "2026-12-17T10:53:00+11:00";
const NOTE = "Recorded " + AT + ": state work_remaining; running workers 1, waiting workers 1, open tasks 1, awaiting verification 1, blocked tasks 4, ready tasks 1, running jobs 0, queued messages 0. Counts may change while work runs; does not prove the model used it. Data only; starts no work.";
const COUNTS = { running_workers: 1, waiting_workers: 1, open_tasks: 1, awaiting_verification: 1, blocked_tasks: 4, ready_tasks: 1, running_jobs: 0, queued_direct_messages: 0 };

const source = (over: Record<string, unknown> = {}) => ({
  kind: "delegated_work",
  name: "Delegated work status",
  origin: "Crew board",
  version: "7c4e000000000000a91b",
  bytes: 192,
  evidence: "included_by_orbyn",
  included: true,
  at: AT,
  state: "work_remaining",
  ...COUNTS,
  note: NOTE,
  ...over,
});

function eventsWith(sources: unknown[]): WireThreadEvent[] {
  return [{
    seq: 1, thread_id: "w-build", run_id: "run-1", ts: AT,
    event: { type: "CUSTOM", name: "context.injection", value: { schema: 1, worker: "w-build", attempt: "run-1", engine: "claude", context_sent: true, instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] }, sources } },
  }] as unknown as WireThreadEvent[];
}

describe("G11 dedicated delegated_work Explain row", () => {
  it("renders the recorded row from raw events with the W5 note, digest/bytes, evidence and state/count hooks", () => {
    const context = contextEvidenceOf(eventsWith([source(), { kind: "provider", origin: "claude", evidence: "unknown" }]), "w-build");
    expect(context.rows).toHaveLength(2);
    const row = context.rows.find((entry) => entry.kind === "delegated_work")!;
    expect(row).toMatchObject({
      name: "Delegated work status",
      origin: "Crew board",
      evidence: "included_by_orbyn",
      included: true,
      bytes: 192,
      delegatedState: "work_remaining",
      delegatedReason: null,
    });
    expect(row.digest).toMatch(/^sha256:/);
    expect(row.detail).toBe(NOTE);
    expect(row.detail).not.toContain("Evidence level");
    expect(JSON.parse(row.delegatedCounts ?? "{}")).toEqual(COUNTS);

    render(<ContextEvidenceView context={context} />);
    const item = document.querySelector('li[data-kind="delegated_work"]') as HTMLElement;
    expect(item).not.toBeNull();
    expect(item).toHaveAttribute("data-delegated-work-state", "work_remaining");
    expect(item).not.toHaveAttribute("data-delegated-work-reason");
    expect(JSON.parse(item.getAttribute("data-delegated-work-counts") ?? "{}")).toEqual(COUNTS);
    expect(screen.getByText("Delegated work status")).toBeInTheDocument();
    expect(screen.getByText("Crew board · 192 bytes · included")).toBeInTheDocument();
    expect(screen.getByText(NOTE)).toBeInTheDocument();
    expect(within(item).getByText("Included by Orbyn")).toBeInTheDocument();
    expect(screen.queryByText(/Evidence level Included by Orbyn/)).toBeNull();
    // The generic raw fallback for other unknown kinds is unchanged.
    expect(document.querySelector('li[data-kind="provider"]')).not.toBeNull();
  });

  it("maps an unknown/data_incomplete row and builds the deterministic fallback detail when the note is absent", () => {
    const context = contextEvidenceOf(eventsWith([source({ state: "unknown", reason: "data_incomplete", note: undefined, running_workers: 200, waiting_workers: 0, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0 })]), "w-build");
    const row = context.rows[0]!;
    expect(row.delegatedState).toBe("unknown");
    expect(row.delegatedReason).toBe("data_incomplete");
    expect(row.detail).toBe(
      "Recorded " + AT + ": state unknown (data_incomplete); running workers 200, waiting workers 0, open tasks 0, awaiting verification 0, blocked tasks 0, ready tasks 0, running jobs 0, queued messages 0. Counts may change while work runs; does not prove the model used it. Data only; starts no work. Counts may be incomplete.",
    );
    expect(row.detail).toContain("Counts may be incomplete.");

    render(<ContextEvidenceView context={context} />);
    const item = document.querySelector('li[data-kind="delegated_work"]') as HTMLElement;
    expect(item).toHaveAttribute("data-delegated-work-state", "unknown");
    expect(item).toHaveAttribute("data-delegated-work-reason", "data_incomplete");
    expect(JSON.parse(item.getAttribute("data-delegated-work-counts") ?? "{}")).toMatchObject({ running_workers: 200 });
    expect(screen.getByText(row.detail)).toBeInTheDocument();
  });

  it("maps the session-view source path with the same dedicated copy and hooks", () => {
    const context = contextEvidenceFromSession({
      schema: 1, attempt_id: "run-1", engine: "claude", at: AT, context_sent: true, instructions_complete: true, omitted: [],
      sources: [source({ version: "sha256:" + "a".repeat(64) })],
    } as unknown as SessionContext);
    const row = context.rows[0]!;
    expect(row).toMatchObject({ kind: "delegated_work", name: "Delegated work status", origin: "Crew board", bytes: 192, evidence: "included_by_orbyn", included: true, delegatedState: "work_remaining" });
    expect(row.detail).toBe(NOTE);
    expect(row.detail).not.toContain("Evidence level");
    render(<ContextEvidenceView context={context} />);
    expect(document.querySelector('li[data-kind="delegated_work"][data-delegated-work-state="work_remaining"]')).not.toBeNull();
  });
});
