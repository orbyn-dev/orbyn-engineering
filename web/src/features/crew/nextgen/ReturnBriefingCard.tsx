import { useEffect, useState, type JSX } from "react";
import type { BriefingItem } from "../../../generated/BriefingItem";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewRoutineChain } from "../../../generated/CrewRoutineChain";
import type { CrewRoutineReceipt } from "../../../generated/CrewRoutineReceipt";
import { OutcomeDigestCard } from "../brief/OutcomeDigestCard";
import type { OutcomeDigestQuery, OutcomeDigestReport } from "../brief/outcomeDigestApi";
import { ReturnBriefingProofRows } from "../home/proof/ProofRows";
import { ReturnBriefingRunRows } from "../home/continuity/ActivityRunRows";
import type { ActivityRunRow } from "../home/continuity/activityRunRowsModel";
import type { ProofRow } from "../home/proof/proofRowsModel";
import { crewNextGenApi, getBriefing } from "./api";
import "./nextgen.css";

export interface ReturnBriefingCardProps {
  briefing: CrewReturnBriefing;
  /** S4 task run-proof rows (proofSummary only); kept separate from the ledger buckets below. */
  proofRows?: readonly ProofRow[];
  /** S2 run-state rows (turn budget, fallback, stopped, goal pause/stop); separate from ledger/proof. */
  runRows?: readonly ActivityRunRow[];
  /** Optional preloaded outcome digest report for this project. */
  outcomeDigest?: OutcomeDigestReport | null;
  /** Optional live outcome digest fetcher; hides cleanly on 404 when absent on server. */
  outcomeDigestFetcher?: (projectId: string, query?: OutcomeDigestQuery) => Promise<OutcomeDigestReport>;
  onApproveRoutine?: (routine: CrewRoutineChain, receipt: CrewRoutineReceipt) => void;
  onKeepRoutinePaused?: (routine: CrewRoutineChain, receipt: CrewRoutineReceipt) => void;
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
    (briefing.pausedRoutineReceipts ?? []).some((receipt) => receipt.status === "paused_for_approval")
  );
}

/** Pass 614 (`crew-return-briefing`): Deterministic, LLM-free Return Briefing card. */
export function ReturnBriefingCard({
  briefing,
  proofRows = [],
  runRows = [],
  outcomeDigest,
  outcomeDigestFetcher,
  onApproveRoutine,
  onKeepRoutinePaused,
  onStopRoutine,
  disabled = false,
}: ReturnBriefingCardProps): JSX.Element {
  const buckets: BucketSpec[] = [
    {
      // The ledger's verified outcomes are decisions/checkpoints/observations/feature/routine
      // receipts, never task check receipts; `Verified outcomes` now names the task run-proof row
      // in the separate Run proof block above, so the ledger bucket says what it is.
      label: "Ledger outcomes",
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

  // Only an actual PausedForApproval receipt pauses a routine. An enabled routine that
  // requires approval but has never paused shows no banner.
  const pausedEntries = (briefing.pausedRoutineReceipts ?? [])
    .filter((receipt) => receipt.status === "paused_for_approval")
    .map((receipt) => ({
      receipt,
      routine: briefing.routines.find((routine) => routine.id === receipt.routineId),
    }))
    .filter((entry): entry is { receipt: CrewRoutineReceipt; routine: CrewRoutineChain } => Boolean(entry.routine));

  return (
    <section className="cng-section" aria-label="Return Briefing">
      {runRows.length > 0 ? <ReturnBriefingRunRows rows={runRows} /> : null}
      {proofRows.length > 0 ? (
        <div className="cng-card cng-card-surface cng-proof-card">
          <ReturnBriefingProofRows rows={proofRows} />
        </div>
      ) : null}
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

      {briefing.projectId && (outcomeDigest !== undefined || outcomeDigestFetcher !== undefined) ? (
        <OutcomeDigestCard
          projectId={briefing.projectId}
          report={outcomeDigest}
          fetcher={outcomeDigestFetcher}
        />
      ) : null}

      {pausedEntries.map(({ routine, receipt }) => (
        <div
          key={`${routine.id}:${receipt.sourceRevision}`}
          className="cng-card cng-card-amber"
          role="status"
          aria-label="Conditional routine chain pause"
        >
          <div className="cng-line">
            <strong className="cng-lead">Routine chain paused · Approval needed</strong>
            <span className="cng-tag cng-tag-amber">{routine.name}</span>
          </div>
          <p className="cng-body">
            Conditional guard paused <strong>{routine.name}</strong> ({routine.actionKind}) at revision{" "}
            <span className="cng-mono">{receipt.sourceRevision}</span> (hop {receipt.hopCount}). No further routine steps
            will run until you approve.
          </p>
          <div className="cng-actions">
            {onApproveRoutine ? (
              <button
                type="button"
                className="cng-btn cng-btn-primary"
                disabled={disabled}
                onClick={() => onApproveRoutine(routine, receipt)}
              >
                Approve next step
              </button>
            ) : null}
            {onKeepRoutinePaused ? (
              <button
                type="button"
                className="cng-btn"
                disabled={disabled}
                onClick={() => onKeepRoutinePaused(routine, receipt)}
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

/** Destination view for the While you were away receipt; Back to Activity lives in RecordDestination. */
export function ProjectReturnBriefing({
  projectId,
  proofRows = [],
  runRows = [],
  outcomeDigestFetcher,
}: {
  projectId: string;
  proofRows?: readonly ProofRow[];
  runRows?: readonly ActivityRunRow[];
  outcomeDigestFetcher?: (projectId: string, query?: OutcomeDigestQuery) => Promise<OutcomeDigestReport>;
}): JSX.Element {
  const api = crewNextGenApi(projectId);
  const [briefing, setBriefing] = useState<CrewReturnBriefing | null>(null);
  const [error, setError] = useState(false);
  const [writeError, setWriteError] = useState(false);
  const [pending, setPending] = useState(0);
  const [version, setVersion] = useState(0);
  useEffect(() => { setBriefing(null); setError(false); setWriteError(false); }, [projectId]);
  useEffect(() => {
    const controller = new AbortController();
    void getBriefing(projectId, controller.signal).then((value) => {
      if (controller.signal.aborted) return;
      if (value.projectId !== projectId) throw new Error("Wrong project");
      setBriefing(value); setError(false);
    }).catch(() => { if (!controller.signal.aborted) { setBriefing(null); setError(true); } });
    return () => controller.abort();
  }, [projectId, version]);
  const retry = () => { setError(false); setWriteError(false); setVersion((count) => count + 1); };
  const write = (action: () => Promise<unknown>) => {
    setPending((count) => count + 1);
    return action().then(() => { setWriteError(false); setVersion((count) => count + 1); return true; }, () => { setWriteError(true); return false; }).finally(() => { setPending((count) => count - 1); });
  };
  if (error) return <div className="cng-dest-error" role="alert">Could not refresh while you were away. <button type="button" className="cng-rec-act" onClick={retry}>Retry</button></div>;
  if (!briefing) return <p role="status" className="cng-dest-loading">Loading…</p>;
  return <>{writeError ? <p className="cng-rec-alert" role="alert">Could not refresh while you were away. <button type="button" className="cng-rec-act" onClick={retry}>Retry</button></p> : null}
    {proofRows.length > 0 || runRows.length > 0 || hasBriefingContent(briefing) ? (
      <ReturnBriefingCard briefing={briefing} proofRows={proofRows} runRows={runRows} outcomeDigestFetcher={outcomeDigestFetcher} disabled={pending > 0}
        onApproveRoutine={(routine, receipt) => write(() => api.approveRoutineChain(routine.id, { sourceRevision: receipt.sourceRevision }))}
        onStopRoutine={(routine) => write(() => api.deleteRoutineChain(routine.id))} />
    ) : (
      <>
        <p>No updates yet.</p>
        {outcomeDigestFetcher ? <OutcomeDigestCard projectId={projectId} fetcher={outcomeDigestFetcher} /> : null}
      </>
    )}</>;
}
