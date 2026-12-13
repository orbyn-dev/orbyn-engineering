import type { CrewGoal } from "../src/generated/CrewGoal.ts";

/** A failed check, two overlapping assignments and a review that cannot begin yet. */
export function invoiceGoal(now = Date.now()): CrewGoal {
  const at = (minute: number) => new Date(now - (20 - minute) * 60_000).toISOString();
  return {
    id: "goal-invoice",
    baseline_head: "b".repeat(40),
    checks: ["npm test"],
    state: "active",
    created_at: at(0),
    updated_at: at(18),
    plan: {
      objective: "Improve invoice exports",
      acceptance: "Export only rows in the account’s local date range and pass keyboard checks.",
      delivery: "pr",
      steps: [
        { id: "csv", kind: "check", title: "Check CSV download", depends_on: ["dates", "boundary"] },
        { id: "review", kind: "review", title: "Review changes", depends_on: ["csv", "examples"] },
        { id: "boundary", kind: "work", title: "Fix date boundary", depends_on: [] },
        { id: "docs", kind: "work", title: "Document date ranges", depends_on: [] },
        { id: "examples", kind: "check", title: "Check documentation examples", depends_on: ["docs"] },
        { id: "dates", kind: "work", title: "Add date controls", depends_on: [] },
        { id: "deliver", kind: "delivery", title: "Open pull request", depends_on: ["review", "csv"] },
      ],
    },
    attempts: [
      { task_id: "dates-1", step_id: "dates", bot_id: "web", bot_name: "Bea", state: "succeeded", queued_at: at(0), started_at: at(1), ended_at: at(7), reason: "Validate the selected range before export.", evidence: "14 keyboard and focus checks passed." },
      { task_id: "boundary-1", step_id: "boundary", bot_id: "api", bot_name: "Kai", state: "succeeded", queued_at: at(0), started_at: at(2), ended_at: at(8), superseded_at: at(15), reason: "Apply the date filter in the export service.", evidence: "Unit checks passed on a UTC account." },
      { task_id: "csv-1", step_id: "csv", bot_id: "qa", bot_name: "Mira", provider: "Codex", model: "GPT-6", effort: "medium", state: "failed", queued_at: at(8), started_at: at(9), ended_at: at(14), superseded_at: at(15), reason: "Test the midnight cutoff in a second time zone.", evidence: "tests/export.spec.ts:84 · 17 of 18 passed\nExpected 12 rows, received 13." },
      { task_id: "boundary-2", step_id: "boundary", bot_id: "api", bot_name: "Kai", state: "running", queued_at: at(15), started_at: at(16), reason: "Use the account time zone instead of UTC before computing the upper bound." },
      { task_id: "docs-1", step_id: "docs", bot_id: "docs", bot_name: "Rue", state: "queued", wait_reason: "Waiting for a project worker slot.", queued_at: at(18), reason: "Explain which dates are included in the export." },
    ],
  };
}
