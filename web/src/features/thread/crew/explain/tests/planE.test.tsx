import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../../../../../../mock/api.ts";
import { skillEvidenceOf } from "../skillEvidence";
import { skillInventoryOfEvents, sessionSkillInventoryOf, SkillInventoryRow } from "../planE/skillInventory";
import { contextAttemptsOf, ContextAttemptsCompare } from "../planE/contextAttempts";
import { receiptBasisOfEvents } from "../planE/selectionBasis";
import { contextEvidenceOf } from "../contextEvidence";
import { ContextEvidenceView } from "../ContextEvidenceView";

let api: MockApi;
beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
  api.reset("crew-plan-e");
});

const view = () => api.handle("GET", "/api/crew/threads/t-done/session").body as {
  skill_inventory?: unknown;
  workers: Array<{ bot_id: string; context?: unknown }>;
};
const workerEvents = () => api.events("w-trace-replay-1", 0);

describe("K5-a Skill library changed row", () => {
  it("reads the session read model and latest raw event, and renders counts, guidance, incomplete note, names and omissions", async () => {
    const user = userEvent.setup();
    const inventory = sessionSkillInventoryOf(view().skill_inventory)!;
    expect(inventory).toMatchObject({ complete: false, counts: { added: 1, changed: 3, removed: 0 }, omitted: { added: 0, changed: 1, removed: 0 } });
    expect(skillInventoryOfEvents(api.events("t-done", 0), "t-done")).toMatchObject({ complete: false, counts: { added: 1, changed: 3, removed: 0 } });
    // A malformed newer event is ignored; the earlier valid one wins.
    expect(skillInventoryOfEvents([...api.events("t-done", 0), { seq: 999, thread_id: "t-done", run_id: "r", ts: "2026-12-16T10:50:00Z", event: { type: "CUSTOM", name: "skill.inventory", value: { added: "no" } } } as never], "t-done")).not.toBeNull();

    render(<SkillInventoryRow inventory={inventory} variant="session" />);
    expect(screen.getByText("Skill library changed · +1 ~3 −0")).toBeInTheDocument();
    expect(screen.getByText("New attempts use this; running attempts keep their pinned revision")).toBeInTheDocument();
    expect(screen.getByText("Inventory incomplete; the list may be partial.")).toBeInTheDocument();
    expect(screen.queryByText(/Added:/)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Skill library changed · \+1 ~3 −0/ }));
    expect(screen.getByText("library:release-checklist")).toBeInTheDocument();
    expect(screen.getByText("library:invoice-export, device:csv-audit")).toBeInTheDocument();
    expect(screen.getByText("1 omitted")).toBeInTheDocument();
    expect(screen.getByText(/Latest recorded skill inventory change on this thread/)).toBeInTheDocument();
    expect(screen.getByText(/Recorded 10:41/)).toBeInTheDocument();
    // No action other than expanding names.
    expect(screen.getAllByRole("button").every((button) => /Skill library changed/.test(button.getAttribute("aria-label") ?? ""))).toBe(true);
  });
});

describe("K7-a attempt comparison", () => {
  it("reads the newest 5 attempts, history flags and counts; defaults to newest vs previous", async () => {
    const user = userEvent.setup();
    const worker = view().workers.find((entry) => entry.bot_id === "build")!;
    const model = contextAttemptsOf(worker.context);
    expect(model).toMatchObject({ applicable: true, historyComplete: false, attemptsOmitted: 2 });
    expect(model.attempts.map((row) => row.attemptId)).toEqual(["attempt-1", "attempt-2", "trace-replay-0", "attempt-4", "trace-replay-1"]);
    expect(model.attempts[4]).toMatchObject({ afterCompaction: true, addedCount: 1, changedCount: 2, removedCount: 0, requiredRestored: ["worker_plan"], sourceCount: 4 });

    render(<ContextAttemptsCompare model={model} />);
    const left = screen.getByRole("combobox", { name: "Attempt" }) as HTMLSelectElement;
    const right = screen.getByRole("combobox", { name: "Compare with" }) as HTMLSelectElement;
    expect(left.value).toBe("4");
    expect(right.value).toBe("3");
    expect(within(left).getByRole("option", { name: "Attempt 5 · newest" })).toBeInTheDocument();
    expect(within(left).getByRole("option", { name: "Attempt 4 · 10:31" })).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Attempt comparison" })).toBeInTheDocument();
    expect(screen.getByText("Added 1 · Changed 2 · Removed 0")).toBeInTheDocument();
    expect(screen.getByText("worker_plan")).toBeInTheDocument();
    expect(screen.getByText("Showing the 5 newest recorded contexts.")).toBeInTheDocument();
    expect(screen.getByText("Older events are outside the 5,000-event history window.")).toBeInTheDocument();
    await user.selectOptions(left, "0");
    expect(screen.getByRole("table", { name: "Attempt comparison" })).toHaveTextContent("attempt-1");
    expect(screen.getByText("Added 2 · Changed 0 · Removed 0")).toBeInTheDocument();

    // Six attempts cap to the five newest; the dropped one counts as omitted.
    const six = contextAttemptsOf({ attempts: Array.from({ length: 6 }, (_, at) => ({ attempt_id: "a" + at, at: "2026-12-16T10:0" + at + ":00Z", source_count: 1 })), history_complete: true, attempts_omitted: 0 });
    expect(six.attempts.map((row) => row.attemptId)).toEqual(["a1", "a2", "a3", "a4", "a5"]);
    expect(six.attemptsOmitted).toBe(1);
    expect(contextAttemptsOf(null).applicable).toBe(false);
  });

  it("shows the clear empty state for a worker with a context record but no attempts", () => {
    api.reset("crew-plan-e");
    const approval = api.handle("GET", "/api/crew/threads/t-approval/session").body as { workers: Array<{ bot_id: string; context?: unknown }> };
    const empty = contextAttemptsOf(approval.workers.find((entry) => entry.bot_id === "build")!.context);
    expect(empty).toMatchObject({ applicable: true, attempts: [], historyComplete: true, attemptsOmitted: 0 });
    render(<ContextAttemptsCompare model={empty} />);
    expect(screen.getByText("No recorded context injection for this thread.")).toBeInTheDocument();
  });

  it("syncs the Compare select and table when attempts grow from 1 to 2 while mounted", () => {
    const one = contextAttemptsOf({
      attempts: [{ attempt_id: "a1", at: "2026-12-16T10:01:00Z", source_count: 1 }],
      history_complete: true,
      attempts_omitted: 0,
    });
    const two = contextAttemptsOf({
      attempts: [
        { attempt_id: "a1", at: "2026-12-16T10:01:00Z", source_count: 1 },
        { attempt_id: "a2", at: "2026-12-16T10:02:00Z", source_count: 2 },
      ],
      history_complete: true,
      attempts_omitted: 0,
    });
    const { rerender } = render(<ContextAttemptsCompare model={one} />);
    const right = screen.getByRole("combobox", { name: "Compare with" }) as HTMLSelectElement;
    expect(right.disabled).toBe(true);
    expect(right.value).toBe("");

    rerender(<ContextAttemptsCompare model={two} />);
    expect(right.disabled).toBe(false);
    expect(right.value).toBe("0");
    const table = screen.getByRole("table", { name: "Attempt comparison" });
    expect(table).not.toHaveTextContent("No earlier attempt");
    expect(within(table).getAllByRole("columnheader")[2]).toHaveTextContent("Attempt 1");
  });
});

describe("K3-a selection basis and bounded purpose", () => {
  it("maps basis labels, reads receipts/selected skills and renders basis + purpose without raw prompt text", () => {
    const events = workerEvents();
    const context = contextEvidenceOf(events, "w-trace-replay-1");
    const skillsRow = context.rows.find((row) => row.kind === "skills")!;
    expect(skillsRow.selected?.map((row) => [row.name, row.label])).toEqual([
      ["invoice-export", "explicit profile"],
      ["release-checklist", "allowed default"],
      ["legacy-export", "approved device"],
    ]);
    expect(skillsRow.selectedOmitted).toBe(1);
    const basis = receiptBasisOfEvents(events, "w-trace-replay-1");
    expect(basis.get("invoice-export")).toEqual({ basis: "explicit_profile", purpose: "Verify the invoice export against the recorded dates." });
    expect(basis.get("csv-audit")).toEqual({ basis: "optional_discovery", purpose: "Check the CSV round trip for [redacted] tokens." });

    // W4's shared receipt parser accepts the new keys; until it lands, feed a receipt row with
    // the same fields to prove the rendering and fallback path.
    const synthetic = skillEvidenceOf([], "w-trace-replay-1");
    synthetic.receipts = [
      { key: "r1", skillId: "invoice-export", source: "Library", file: null, digest: "sha256:7a7a…7a7a", revision: null, partial: false, originalDigest: null, originalBytes: null, deliveredBytes: null, at: "10:43", count: 1, selectionBasis: "explicit_profile", purpose: "Verify the invoice export against the recorded dates." } as never,
      { key: "r2", skillId: "csv-audit", source: "Library", file: null, digest: "sha256:7a7a…7a7a", revision: null, partial: false, originalDigest: null, originalBytes: null, deliveredBytes: null, at: "10:43", count: 1, selectionBasis: "optional_discovery", purpose: "Check the CSV round trip for [redacted] tokens." } as never,
    ];
    render(<ContextEvidenceView context={context} skills={synthetic} showSkills receiptBasis={basis} />);
    expect(screen.getByText(/Selected: invoice-export \(explicit profile\), release-checklist \(allowed default\), legacy-export \(approved device\) · \+1 more/)).toBeInTheDocument();
    expect(screen.getByText(/Selection basis: explicit profile · Purpose: Verify the invoice export against the recorded dates\./)).toBeInTheDocument();
    expect(screen.getByText(/Selection basis: optional discovery · Purpose: Check the CSV round trip for \[redacted\] tokens\./)).toBeInTheDocument();
  });
});
