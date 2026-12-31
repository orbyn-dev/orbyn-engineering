import { useEffect, useLayoutEffect, useRef, useState, type JSX } from "react";
import { ApiFailure } from "../../../api/client";
import type { BriefingItem } from "../../../generated/BriefingItem";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewRoutineChain } from "../../../generated/CrewRoutineChain";
import type { CrewRoutineReceipt } from "../../../generated/CrewRoutineReceipt";
import type { RoutineActionKind } from "../../../generated/RoutineActionKind";
import { ConfirmDialog } from "../../../ui/Dialog";
import { OutcomeDigestCard } from "../brief/OutcomeDigestCard";
import type { OutcomeDigestQuery, OutcomeDigestReport } from "../brief/outcomeDigestApi";
import { ReturnBriefingProofRows } from "../home/proof/ProofRows";
import { ReturnBriefingRunRows } from "../home/continuity/ActivityRunRows";
import type { ActivityRunRow } from "../home/continuity/activityRunRowsModel";
import type { ProofRow } from "../home/proof/proofRowsModel";
import { crewNextGenApi, getBriefing } from "./api";
import { AutonomousOutcomesSummary } from "./futures";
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
  /** Optional autonomous maintenance state to surface SQLite-aggregated maintenance outcomes. */
  maintenance?: CrewMaintenanceState | null;
  onApproveRoutine?: (routine: CrewRoutineChain, receipt: CrewRoutineReceipt) => void;
  onKeepRoutinePaused?: (routine: CrewRoutineChain, receipt: CrewRoutineReceipt) => void;
  onStopRoutine?: (routine: CrewRoutineChain) => void | Promise<unknown>;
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

export function formatLocaleTimestamp(iso: string): string {
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return iso;
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

const ROUTINE_ACTION_LABELS: Record<RoutineActionKind, string> = {
  compare_design_drift: "Design drift check",
  run_visual_check: "Visual check",
  prepare_correction: "Prepare correction",
  independent_review: "Independent review",
  prepare_linked_pr: "Prepare linked PR",
  revalidate_feature: "Revalidate feature",
};

function formatRoutineAction(kind: RoutineActionKind): string {
  return ROUTINE_ACTION_LABELS[kind] ?? String(kind).replaceAll("_", " ");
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
  maintenance,
  onApproveRoutine,
  onKeepRoutinePaused,
  onStopRoutine,
  disabled = false,
}: ReturnBriefingCardProps): JSX.Element {
  const [pendingDelete, setPendingDelete] = useState<CrewRoutineChain | null>(null);
  useEffect(() => {
    setPendingDelete((current) =>
      current && briefing.routines.some((routine) => routine.id === current.id) ? current : null,
    );
  }, [briefing.projectId, briefing.routines]);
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
          <div className="cng-tags">
            <span className="cng-tag">Verified record</span>
            {briefing.generatedAt ? (
              <span className="cng-tag cng-tag-muted">{formatLocaleTimestamp(briefing.generatedAt)}</span>
            ) : null}
          </div>
        </div>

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

      {maintenance && (maintenance.policy || (maintenance.jobs && maintenance.jobs.length > 0)) ? (
        <AutonomousOutcomesSummary policy={maintenance.policy} jobs={maintenance.jobs} />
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
            Paused <strong>{routine.name}</strong> ({formatRoutineAction(routine.actionKind)}) at revision{" "}
            <span className="cng-mono">{receipt.sourceRevision}</span>, step {receipt.hopCount + 1}. No further routine steps
            will run until you approve.
          </p>
          <div className="cng-actions">
            {onApproveRoutine ? (
              <button
                type="button"
                className="cng-btn cng-btn-primary"
                aria-label={`Approve next step for ${routine.name}`}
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
                aria-label={`Keep paused for ${routine.name}`}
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
                aria-label={`Delete routine ${routine.name}`}
                disabled={disabled}
                onClick={() => setPendingDelete(routine)}
              >
                Delete routine
              </button>
            ) : null}
          </div>
        </div>
      ))}

      {pendingDelete && onStopRoutine ? (
        <ConfirmDialog
          title={`Delete routine “${pendingDelete.name}”?`}
          confirmLabel="Delete routine"
          cancelLabel="Cancel"
          tone="danger"
          cancelFocus
          onClose={() => setPendingDelete(null)}
          onConfirm={async () => {
            const result = await onStopRoutine(pendingDelete);
            if (result === false) {
              throw new ApiFailure("routine_delete_failed", `Could not delete routine ${pendingDelete.name}.`, 0);
            }
          }}
        >
          <p className="cng-body">
            This permanently removes the saved routine <strong>{pendingDelete.name}</strong> ({formatRoutineAction(pendingDelete.actionKind)}) and cannot be undone.
          </p>
          <p className="cng-muted">
            Choose Cancel to keep the routine saved and leave this step paused.
          </p>
        </ConfirmDialog>
      ) : null}
    </section>
  );
}

const briefingListeners = new Map<string, Set<() => void>>();

/** Subscribe to routine approval/stop mutations so mounted ActivityRecords refresh live. */
export function subscribeBriefingChanged(projectId: string, listener: () => void): () => void {
  let set = briefingListeners.get(projectId);
  if (!set) { set = new Set(); briefingListeners.set(projectId, set); }
  set.add(listener);
  return () => {
    set?.delete(listener);
    if (set && set.size === 0) briefingListeners.delete(projectId);
  };
}

function notifyBriefingChanged(projectId: string): void {
  briefingListeners.get(projectId)?.forEach((listener) => listener());
}

/** Destination view for the While you were away receipt; Back to Activity lives in RecordDestination. */
export function ProjectReturnBriefing({
  projectId,
  proofRows = [],
  runRows = [],
  outcomeDigestFetcher,
  maintenance,
  maintenanceFetcher,
  onBriefingChanged,
  onSettled,
}: {
  projectId: string;
  proofRows?: readonly ProofRow[];
  runRows?: readonly ActivityRunRow[];
  outcomeDigestFetcher?: (projectId: string, query?: OutcomeDigestQuery) => Promise<OutcomeDigestReport>;
  maintenance?: CrewMaintenanceState | null;
  maintenanceFetcher?: (projectId: string, signal: AbortSignal) => Promise<CrewMaintenanceState>;
  onBriefingChanged?: () => void;
  onSettled?: () => void;
}): JSX.Element {
  const api = crewNextGenApi(projectId);
  const [briefing, setBriefing] = useState<CrewReturnBriefing | null>(null);
  const [loadedMaintenance, setLoadedMaintenance] = useState<CrewMaintenanceState | null>(null);
  const [error, setError] = useState(false);
  const [writeError, setWriteError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [pending, setPending] = useState(0);
  const [version, setVersion] = useState(0);
  const [loadedVersion, setLoadedVersion] = useState(-1);
  const containerRef = useRef<HTMLDivElement>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  const restoreFocusRef = useRef(false);
  useEffect(() => {
    setBriefing(null);
    setLoadedMaintenance(null);
    setError(false);
    setWriteError(null);
    setStatusMessage(null);
    setLoadedVersion(-1);
    restoreFocusRef.current = false;
  }, [projectId]);
  useEffect(() => {
    const controller = new AbortController();
    void getBriefing(projectId, controller.signal).then((value) => {
      if (controller.signal.aborted) return;
      if (value.projectId !== projectId) throw new Error("Wrong project");
      setBriefing(value);
      setError(false);
      setLoadedVersion(version);
    }).catch(() => { if (!controller.signal.aborted) { setBriefing(null); setError(true); } });
    if (maintenanceFetcher) {
      void maintenanceFetcher(projectId, controller.signal).then((value) => {
        if (!controller.signal.aborted && value.projectId === projectId) setLoadedMaintenance(value);
      }).catch(() => undefined);
    }
    return () => controller.abort();
  }, [projectId, version, maintenanceFetcher]);
  useEffect(() => {
    if (!restoreFocusRef.current || pending > 0 || loadedVersion < version || !statusMessage) return;
    restoreFocusRef.current = false;
    const active = document.activeElement;
    const droppedOrInside = !active || active === document.body || active === document.documentElement || Boolean(containerRef.current?.contains(active));
    if (droppedOrInside) statusRef.current?.focus({ preventScroll: true });
  }, [loadedVersion, version, statusMessage, pending]);
  const settled = Boolean(briefing) || error;
  useLayoutEffect(() => {
    if (settled) onSettled?.();
  }, [settled, projectId, onSettled]);
  const retry = () => { setError(false); setWriteError(null); setStatusMessage(null); setVersion((count) => count + 1); };
  const write = (action: () => Promise<unknown>, errorMessage: string, successMessage: string) => {
    restoreFocusRef.current = true;
    setPending((count) => count + 1);
    return action().then(() => {
      setWriteError(null);
      setStatusMessage(successMessage);
      setVersion((count) => count + 1);
      notifyBriefingChanged(projectId);
      onBriefingChanged?.();
      return true;
    }, () => {
      restoreFocusRef.current = false;
      setStatusMessage(null);
      setWriteError(errorMessage);
      return false;
    }).finally(() => { setPending((count) => count - 1); });
  };
  const deleteRoutine = (routine: CrewRoutineChain) => {
    restoreFocusRef.current = true;
    setPending((count) => count + 1);
    return api.deleteRoutineChain(routine.id).then(() => {
      setWriteError(null);
      setStatusMessage(`Deleted routine ${routine.name}.`);
      setVersion((count) => count + 1);
      notifyBriefingChanged(projectId);
      onBriefingChanged?.();
    }, () => {
      restoreFocusRef.current = false;
      setStatusMessage(null);
      throw new ApiFailure("routine_delete_failed", "Could not delete routine.", 0);
    }).finally(() => { setPending((count) => count - 1); });
  };
  const effectiveMaintenance = maintenance ?? loadedMaintenance;
  const hasMaintenance = Boolean(effectiveMaintenance?.policy || (effectiveMaintenance?.jobs?.length ?? 0) > 0);
  if (error) return <div className="cng-dest-error" role="alert">Could not refresh while you were away. <button type="button" className="cng-rec-act" onClick={retry}>Retry</button></div>;
  if (!briefing) return <p role="status" className="cng-dest-loading">Loading…</p>;
  return <div ref={containerRef} className="cng-section">{writeError ? <p className="cng-rec-alert" role="alert">{writeError} <button type="button" className="cng-rec-act" onClick={retry}>Retry</button></p> : null}
    {statusMessage ? <p ref={statusRef} className="cng-card cng-card-surface cng-body" role="status" tabIndex={-1} data-testid="routine-approval-status">{statusMessage}</p> : null}
    {proofRows.length > 0 || runRows.length > 0 || hasBriefingContent(briefing) || hasMaintenance ? (
      <ReturnBriefingCard briefing={briefing} proofRows={proofRows} runRows={runRows} outcomeDigestFetcher={outcomeDigestFetcher} maintenance={effectiveMaintenance} disabled={pending > 0}
        onApproveRoutine={(routine, receipt) => write(() => api.approveRoutineChain(routine.id, { sourceRevision: receipt.sourceRevision }), "Could not approve routine.", `Approved next step for ${routine.name}.`)}
        onStopRoutine={deleteRoutine} />
    ) : (
      <>
        <p>No updates yet.</p>
        {outcomeDigestFetcher ? <OutcomeDigestCard projectId={projectId} fetcher={outcomeDigestFetcher} /> : null}
      </>
    )}</div>;
}
