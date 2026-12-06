import { Button } from "../../../../ui/controls";
import { Chip, RISK_LABEL } from "./parts";
import type { Risk } from "./model";

export interface StoppedRun {
  title: string;
  risk?: Risk;
  /** "Background crew · Fri 6 Nov · Claude Code · Sonnet 5.5 · crew/ci-fix · 2 of 3 changes finished" */
  meta: string;
  checks?: string;
  notVerified?: number;
  budget: string;
  statusLabel?: string;
  reason?: string;
  actionLabel?: string;
  tone?: "amber" | "plain";
  planned?: boolean;
}

const DEFAULT_REASON = "It reached its budget. What it finished is merged or ready; the rest is listed.";

/**
 * A background run waiting for review (for example one that reached its budget): Stopped with its reason,
 * not Failed, with what it spent and one action to open the run. Risk, checks and Planned are drawn only when supplied.
 */
export function StoppedBudgetItem({ run, onOpen }: { run: StoppedRun; onOpen?(): void }) {
  const status = run.statusLabel ?? "Stopped · Budget";
  const tone = run.tone ?? "amber";
  const reason = run.reason !== undefined ? run.reason : DEFAULT_REASON;
  const details = [
    run.checks !== undefined ? `Checks ${run.checks}` : null,
    run.notVerified !== undefined ? `Not verified: ${run.notVerified}` : null,
    run.budget,
  ].filter((part): part is string => Boolean(part));
  const hasChips = run.risk !== undefined || run.planned === true;

  return (
    <article className={tone === "plain" ? "ap-box ap-box-plain" : "ap-box ap-box-am"} aria-label={`${run.title} · ${status}`}>
      {hasChips ? (
        <div className="ap-chips">
          {run.risk !== undefined ? <Chip tone="plain">{RISK_LABEL[run.risk].replace(" risk", "")}</Chip> : null}
          {run.planned === true ? <Chip tone="plain">Planned</Chip> : null}
        </div>
      ) : null}
      <h4>{run.title} · {status}</h4>
      <p className="ap-muted">{run.meta}</p>
      {details.length > 0 ? <p className="ap-muted">{details.join(" · ")}</p> : null}
      {onOpen ? (
        <div className="ap-acts">
          <Button small onClick={onOpen}>{run.actionLabel ?? "Open what it finished"}</Button>
        </div>
      ) : null}
      {reason ? <p><b>{status}</b> {reason}</p> : null}
    </article>
  );
}
