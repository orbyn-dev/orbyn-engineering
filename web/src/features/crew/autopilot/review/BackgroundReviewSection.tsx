import type { AutopilotBackgroundReviewItem } from "../../../../generated/AutopilotBackgroundReviewItem";
import { navigate } from "../../../../product/state/route";
import { STOP_REASON, templateNameOf } from "../approvals/backgroundModel";
import { useRunFocus } from "../approvals/runFocus";
import { StoppedBudgetItem, type StoppedRun } from "../approvals/StoppedItem";
import { whenLong } from "../approvals/when";
import "../approvals/autopilot.css";

const BUDGET_DEFAULT_REASON = "It reached its budget. What it finished is merged or ready; the rest is listed.";

function formatStamp(iso: string): string {
  return Number.isFinite(Date.parse(iso)) ? whenLong(iso) : iso;
}

function statusOf(item: AutopilotBackgroundReviewItem): string {
  if (item.state === "stopped") {
    const reason = item.stop_reason ? (STOP_REASON[item.stop_reason] ?? item.stop_reason) : null;
    return reason ? `Stopped · ${reason}` : "Stopped";
  }
  if (item.state === "needs_review") return "Needs review";
  return "Running";
}

function stoppedRunOf(item: AutopilotBackgroundReviewItem): StoppedRun {
  const meta = [templateNameOf(item.template), formatStamp(item.ended_at ?? item.started_at)].filter(Boolean).join(" · ");
  const budget = `${item.turns_spent} of ${item.budget.turns} turns · ${item.minutes_spent} of ${item.budget.minutes} min`;
  if (item.stop_reason === "budget") {
    return {
      title: item.crew_name,
      meta,
      budget,
      statusLabel: "Stopped · Budget",
      tone: "amber",
      reason: item.review_reason?.trim() || BUDGET_DEFAULT_REASON,
      actionLabel: "Open what it finished",
    };
  }
  return {
    title: item.crew_name,
    meta,
    budget,
    statusLabel: statusOf(item),
    tone: item.state === "stopped" ? "amber" : "plain",
    reason: item.review_reason?.trim() ?? "",
    actionLabel: "Open the run",
  };
}

/** Background runs that stopped without a merge and wait for review, listed beside the merge queue with no invented risk or checks. */
export function BackgroundReviewSection({ runs, total }: { runs: readonly AutopilotBackgroundReviewItem[]; total?: number }) {
  if (runs.length === 0) return null;
  return (
    <section className="crew-list" aria-label="Background runs waiting for review">
      {runs.map((item) => (
        <StoppedBudgetItem
          key={item.run_id}
          run={stoppedRunOf(item)}
          onOpen={() => {
            useRunFocus.getState().ask(item.run_id, item.project_id);
            navigate({ name: "crew", tab: "background" });
          }}
        />
      ))}
      {(total ?? 0) > runs.length ? (
        <p className="ap-muted" role="status">
          Showing {runs.length} of {total} background runs waiting for review.
        </p>
      ) : null}
    </section>
  );
}
