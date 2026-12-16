import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { planRestoreWorkerLog } from "../../../../../../mock/crew/sessionViewGeneric.ts";
import { ContextEvidenceView } from "../ContextEvidenceView";
import { contextEvidenceOf } from "../contextEvidence";

describe("F5 restored-plan source in Explain", () => {
  it("maps the restored_plan source row and restore facts without inventing a plan", () => {
    const events = planRestoreWorkerLog("w-trace-replay-1");
    const context = contextEvidenceOf(events, "w-trace-replay-1");
    expect(context.afterCompaction).toBe(true);
    expect(context.restoreRequired).toContain("worker_plan");
    const row = context.rows.find((entry) => entry.kind === "restored_plan")!;
    expect(row).toMatchObject({
      name: "Worker plan (restored once) · 8 items",
      origin: "Orbyn plan restore",
      evidence: "included_by_orbyn",
      included: true,
      count: 8,
    });
    expect(row.detail).toBe("Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only: no plan is invented and the Chief's checklist is never substituted.");

    render(<ContextEvidenceView context={context} />);
    expect(screen.getAllByText("Restored after compaction").length).toBeGreaterThan(0);
    expect(screen.getByText(/Required restored: worker plan\./)).toBeInTheDocument();
    expect(screen.getByText("Worker plan (restored once) · 8 items")).toBeInTheDocument();
  });
});
