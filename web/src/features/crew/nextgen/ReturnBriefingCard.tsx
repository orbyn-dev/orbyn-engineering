import type { JSX } from "react";
import { RecordSection } from "./ActivityRecords";
import type { BriefingItem } from "../../../generated/BriefingItem";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewRoutineChain } from "../../../generated/CrewRoutineChain";
import { getBriefing } from "./api";
import { registerView } from "../../../product/kernel/contributions";
import "./nextgen.css";

export const RETURN_BRIEFING_VIEW_ID = "crew.return-briefing.v1";

export interface ReturnBriefingCardProps {
  briefing: CrewReturnBriefing;
  onApproveRoutine?: (routine: CrewRoutineChain) => void;
  onKeepRoutinePaused?: (routine: CrewRoutineChain) => void;
  onStopRoutine?: (routine: CrewRoutineChain) => void;
  disabled?: boolean;
}

interface BucketSpec {
  label: string;
  items: BriefingItem[];
  countLabel: (count: number) => string;
  tone: "ink" | "amber" | "red";
}

function tagClass(tone: "ink" | "amber" | "red"): string {
  if (tone === "amber") return "cng-tag cng-tag-amber";
  if (tone === "red") return "cng-tag cng-tag-red";
  return "cng-tag";
}

function summarizeBucket(items: BriefingItem[]): string {
  if (items.length === 0) return "None recorded.";
  return items.map((item) => (item.summary ? `${item.title}: ${item.summary}` : item.title)).join(" · ");
}

export function hasBriefingContent(briefing: CrewReturnBriefing): boolean {
  return (
    briefing.recommendedNextActions.length > 0 ||
    briefing.verifiedOutcomes.length > 0 ||
    briefing.unresolvedBlockers.length > 0 ||
    briefing.decisionsNeedingAttention.length > 0 ||
    briefing.pausedCheckpoints.length > 0 ||
    briefing.discoveredRegressions.length > 0 ||
    briefing.routines.some((routine) => routine.enabled && routine.requiresApproval)
  );
}

/** Pass 614 (`crew-return-briefing`): Deterministic, LLM-free Return Briefing card. */
export function ReturnBriefingCard({
  briefing,
  onApproveRoutine,
  onKeepRoutinePaused,
  onStopRoutine,
  disabled = false,
}: ReturnBriefingCardProps): JSX.Element {
  const buckets: BucketSpec[] = [
    {
      label: "Verified outcomes",
      items: briefing.verifiedOutcomes,
      countLabel: (n) => `${n} verified`,
      tone: "ink",
    },
    {
      label: "Unresolved blockers",
      items: briefing.unresolvedBlockers,
      countLabel: (n) => `${n} ${n === 1 ? "blocker" : "blockers"}`,
      tone: briefing.unresolvedBlockers.length > 0 ? "amber" : "ink",
    },
    {
      label: "Challenged decisions",
      items: briefing.decisionsNeedingAttention,
      countLabel: (n) => `${n} challenged`,
      tone: briefing.decisionsNeedingAttention.length > 0 ? "amber" : "ink",
    },
    {
      label: "Paused checkpoints",
      items: briefing.pausedCheckpoints,
      countLabel: (n) => `${n} paused`,
      tone: briefing.pausedCheckpoints.length > 0 ? "amber" : "ink",
    },
    {
      label: "Discovered regressions",
      items: briefing.discoveredRegressions,
      countLabel: (n) => `${n} ${n === 1 ? "regression" : "regressions"}`,
      tone: briefing.discoveredRegressions.length > 0 ? "red" : "ink",
    },
  ];

  const pausedRoutines = briefing.routines.filter((routine) => routine.enabled && routine.requiresApproval);

  return (
    <section className="cng-section" aria-label="Return Briefing">
      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <h3 className="cng-title">Return Briefing</h3>
          <div className="cng-tags">
            <span className="cng-tag">LLM-free · Ledger only</span>
            {briefing.generatedAt ? (
              <span className="cng-tag cng-tag-muted">{briefing.generatedAt}</span>
            ) : null}
          </div>
        </div>
        <p className="cng-muted">
          Deterministic summary compiled directly from verified ledger events. Zero generative text.
        </p>

        <div className="cng-stack">
          {buckets.map((bucket) => (
            <div key={bucket.label} className="cng-bucket">
              <div className="cng-line">
                <strong>{bucket.label}</strong>
                <span className={tagClass(bucket.tone)}>{bucket.countLabel(bucket.items.length)}</span>
              </div>
              <p className="cng-muted">{summarizeBucket(bucket.items)}</p>
            </div>
          ))}
        </div>

        {briefing.recommendedNextActions.length > 0 ? (
          <div className="cng-bucket">
            <strong>Recommended next actions</strong>
            <ul className="cng-list">
              {briefing.recommendedNextActions.map((action) => (
                <li key={action} className="cng-muted">
                  {action}
                </li>
              ))}
            </ul>
          </div>
        ) : null}
      </div>

      {pausedRoutines.map((routine) => (
        <div
          key={routine.id}
          className="cng-card cng-card-amber"
          role="status"
          aria-label="Conditional routine chain pause"
        >
          <div className="cng-line">
            <strong className="cng-lead">Routine chain paused · Approval needed</strong>
            <span className="cng-tag cng-tag-amber">{routine.name}</span>
          </div>
          <p className="cng-body">
            Conditional guard paused <strong>{routine.name}</strong> ({routine.actionKind}). No further routine steps
            will run until you approve.
          </p>
          <div className="cng-actions">
            {onApproveRoutine ? (
              <button
                type="button"
                className="cng-btn cng-btn-primary"
                disabled={disabled}
                onClick={() => onApproveRoutine(routine)}
              >
                Approve next step
              </button>
            ) : null}
            {onKeepRoutinePaused ? (
              <button
                type="button"
                className="cng-btn"
                disabled={disabled}
                onClick={() => onKeepRoutinePaused(routine)}
              >
                Keep paused
              </button>
            ) : null}
            {onStopRoutine ? (
              <button
                type="button"
                className="cng-btn cng-btn-danger"
                disabled={disabled}
                onClick={() => onStopRoutine(routine)}
              >
                Stop routine
              </button>
            ) : null}
          </div>
        </div>
      ))}
    </section>
  );
}

/** Keep the activity feed independent of the project briefing until it is opened. */
export function ProjectReturnBriefing({ projectId }: { projectId: string }): JSX.Element {
  return (
    <RecordSection title="While you were away" projectId={projectId} load={getBriefing}>
      {(briefing) => hasBriefingContent(briefing)
        ? <ReturnBriefingCard briefing={briefing} />
        : <p>No updates yet.</p>}
    </RecordSection>
  );
}

// The existing card is the compiled contribution for the stable Kernel view id.
registerView(RETURN_BRIEFING_VIEW_ID, ProjectReturnBriefing);
