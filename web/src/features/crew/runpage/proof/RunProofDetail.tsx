// Pass 643 run-proof detail family (detail / stale / unknown / narrow), client-only.
//
// Reuses the Run page's existing stops (stale.ts, FlowTaskGates, useRunVerify) and the approved
// frame copy. It reads only existing records; scenario/input/grant freshness and the local
// incomplete report are deferred (owner D2) and are never faked here. Green appears only when
// Fresh + Verified on this device; stale/historical/unknown are never green.
import { Shield, ShieldAlert } from "lucide-react";
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import { isFinalProofTask, LIVE_ABSENT_REASON, proofSummary, SIGN_FINAL_ONLY } from "./proofSummary";
import { VerifyAction } from "../SignedProof";
import { useRunVerify } from "../useRunVerify";
import "./proof.css";

export interface RunProofDetailProps {
  detail: FlowTaskDetail;
  run: FlowRunPage | null;
  taskId: string;
  /** The pull request's head now, from the pull request page's read; null/undefined when unread -> Unknown. */
  currentHead?: string | null;
  liveTaskAbsent?: boolean;
  /** `SessionContextAttempt.brief_digest` when a caller can join it; otherwise Not recorded. */
  briefDigest?: string | null;
  /** Goal acceptance when an existing caller has it; otherwise Not recorded. */
  goalAcceptance?: string | null;
  /** Existing `FlowTaskGates` read when a caller already has it; otherwise the detail's gate rows are used. */
  gates?: FlowTaskGates | null;
}

/**
 * "Run proof" detail: claim → inputs → commit/tree/environment → check/review receipt →
 * freshness → recorded/links. The Verify action runs only on click and signs only the final
 * work task; the signing time is never shown before an explicit verify response.
 */
export function RunProofDetail(props: RunProofDetailProps) {
  const { taskId, detail, run, liveTaskAbsent = false } = props;
  const pull = run?.pull;
  // A task can be proved again, even on the same head. Retire the old
  // verification and any in-flight response before showing a different receipt.
  // The observed forge head alone changes freshness, not the stored receipt.
  const receipt = JSON.stringify([
    taskId, detail.row.id, run?.task, run?.crew, isFinalProofTask(detail, run), liveTaskAbsent,
    run?.commit, pull?.number, pull?.commit, pull?.head, pull?.proof ?? run?.checks,
  ]);
  return <ReceiptDetail key={receipt} {...props} />;
}

function ReceiptDetail({
  detail,
  run,
  taskId,
  currentHead = null,
  liveTaskAbsent = false,
  briefDigest = null,
  goalAcceptance = null,
  gates = null,
}: RunProofDetailProps) {
  const final = isFinalProofTask(detail, run);
  const disabledReason = !final ? SIGN_FINAL_ONLY : liveTaskAbsent ? LIVE_ABSENT_REASON : null;
  const verify = useRunVerify(taskId, disabledReason);
  const summary = proofSummary({
    detail,
    run,
    currentHead,
    gates,
    verify: verify.verifyView,
    verifyError: verify.verifyError,
    briefDigest,
    goalAcceptance,
    liveTaskAbsent,
  });

  const stale = summary.state === "stale";
  const verified = summary.verifyState === "verified";
  const statePill = summary.green ? "good" : summary.state === "unknown" ? "muted" : "wait";

  return (
    <section
      className={`rp-sec rp-proof${summary.green ? " rp-proof-green" : ""}`}
      id="run-proof"
      aria-label="Run proof"
      data-proof-state={summary.state}
    >
      <div className="rp-proof-head">
        <span className="rp-proof-icon" aria-hidden>
          {verified ? <Shield size={16} /> : <ShieldAlert size={16} />}
        </span>
        <div className="rp-proof-title">
          <h3>Run proof · {summary.taskName}</h3>
          <p className="rp-muted">{summary.claimHeadSmall}</p>
        </div>
        <div className="rp-proof-pills">
          <span className={`rp-chip rp-proof-pill rp-proof-pill-${statePill}`}>
            {summary.state === "fresh" ? "Fresh" : summary.state === "stale" ? "Stale" : "Unknown"}
          </span>
          {stale ? <span className="rp-chip rp-proof-pill rp-proof-pill-muted">Historical</span> : null}
          {summary.green ? (
            <span className="rp-chip rp-proof-pill rp-proof-pill-good">Run proof</span>
          ) : (
            <span className="rp-chip rp-proof-pill rp-proof-pill-muted">{summary.verifiedPill}</span>
          )}
        </div>
      </div>
      <p className="rp-muted rp-proof-snapshot">This page is a snapshot of this device’s records.</p>
      <div
        className={`rp-proof-banner rp-proof-banner-${summary.bannerTone}`}
        role="note"
      >
        <b>{summary.bannerTitle}</b>{" "}
        <span>{summary.bannerBody}</span>{" "}
        <span className="rp-muted">{summary.bannerNote}</span>
      </div>
      <dl className="rp-proof-rows">
        <div className="rp-proof-row">
          <dt>Claim</dt>
          <dd>
            <b>{summary.claimTitle}</b>
            <p>{summary.claimDetail}</p>
          </dd>
        </div>
        <div className="rp-proof-row">
          <dt>Inputs</dt>
          <dd>
            <b>What this claim depends on</b>
            <p>
              Goal acceptance: {summary.inputs.goalAcceptance} · Brief purpose: {summary.inputs.briefPurpose} · Checks:{" "}
              {summary.inputs.checks}
            </p>
            <p>
              Brief digest: {summary.inputs.briefDigest}
              {summary.inputs.briefDigest === "Not recorded" ? "" : " (worker context brief; not a check or review receipt)"} ·
              Scenario/fixture and input/grant freshness: {summary.inputs.scenario}
            </p>
          </dd>
        </div>
        <div className="rp-proof-row">
          <dt>Commit, tree and environment</dt>
          <dd>
            <b>
              {summary.commitText} · Tree: {summary.treeText} · Clean checkout: {summary.cleanText} · Environment:{" "}
              {summary.environmentText}
            </b>
            <p>{summary.commitNote}</p>
            <p>{summary.bindText}</p>
          </dd>
        </div>
        <div className="rp-proof-row">
          <dt>Check and review receipt</dt>
          <dd>
            <b>{summary.receiptText}</b>
            <p>
              Not verified: {summary.notVerifiedText} · Gate provenance: {summary.gatesText} · {summary.mergeGateText}
            </p>
            <p>{summary.receiptNote}</p>
            <div className="rp-proof-verify">
              <VerifyAction
                verifying={verify.verifying}
                disabled={verify.disabled}
                disabledReason={summary.verifyDisabledReason}
                onVerify={() => void verify.verify()}
                status={summary.signedText}
                statusClass={summary.verifyClass}
                statusRole={summary.verifyState === "idle" ? undefined : "status"}
              />
            </div>
          </dd>
        </div>
        <div className="rp-proof-row">
          <dt>Freshness</dt>
          <dd>
            <b>{summary.freshnessTitle}</b>
            <p>{summary.freshnessNote}</p>
          </dd>
        </div>
        <div className="rp-proof-row">
          <dt>Recorded and links</dt>
          <dd>
            <b>{summary.recordedText}</b>
            <p className="rp-proof-links">
              <a href={summary.activityHref}>Open Activity</a>{" · "}
              <a href={summary.checksHref}>Run checks</a>
              {summary.pullUrl ? (
                <>
                  {" · "}
                  <a href={summary.pullUrl} target="_blank" rel="noreferrer">
                    Open pull request
                  </a>
                </>
              ) : null}
            </p>
          </dd>
        </div>
      </dl>
      <p className="rp-proof-sources">{summary.sourcesText}</p>
    </section>
  );
}
