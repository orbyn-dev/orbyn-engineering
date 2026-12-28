// Pass 643 run-proof detail family (detail / stale / unknown / narrow), client-only.
//
// Reuses the Run page's existing stops (stale.ts, FlowTaskGates, useRunVerify) and the approved
// frame copy. It reads only existing records; scenario/input/grant freshness and the local
// incomplete report are deferred (owner D2) and are never faked here. Green appears only when
// Fresh + Verified on this device; stale/historical/unknown are never green.
import { useLayoutEffect, useRef, useState } from "react";
import type { FlowFinding } from "../../../../generated/FlowFinding";
import { isClickableCrewPath } from "../link";
import { cleanText } from "../sanitize";
import { isHead, shortHead } from "../stale";
import { Shield, ShieldAlert } from "lucide-react";
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import { isFinalProofTask, LIVE_ABSENT_REASON, proofSummary, SIGN_FINAL_ONLY } from "./proofSummary";
import { VerifyAction } from "../SignedProof";
import { runReceipt, useRunVerify } from "../useRunVerify";
import { DraftFollowUp } from "./DraftFollowUp";
import { returningFinding } from "./followUp";
import "./proof.css";

export interface RunProofDetailProps {
  showFinding?: (index: number) => void;
  listedCount?: number;
  detail: FlowTaskDetail;
  run: FlowRunPage | null;
  taskId: string;
  /** The pull request's head now, from the pull request page's read; null/undefined when unread -> Unknown. */
  currentHead?: string | null;
  liveTaskAbsent?: boolean;
  readOnly?: boolean;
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
  // A task can be proved again, even on the same head. Retire the old
  // verification and any in-flight response before showing a different receipt.
  // The observed forge head alone changes freshness, not the stored receipt.
  const receipt = JSON.stringify([
    taskId, detail.row.id, isFinalProofTask(detail, run), liveTaskAbsent, ...runReceipt(run),
  ]);
  return <ReceiptDetail key={receipt} {...props} />;
}

function ReceiptDetail({
  showFinding, listedCount, readOnly,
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
      {final && taskId && taskId === detail.row.id && run?.task === taskId && run.crew === detail.crew
        && detail.findings.some((item) => isHead(item.commit) || item.evidence?.trim()) ? (
          <FindingEvidence key={detail.crew} run={run} readOnly={readOnly || liveTaskAbsent} findings={detail.findings} showFinding={showFinding} listedCount={listedCount} />
        ) : null}
      <p className="rp-proof-sources">{summary.sourcesText}</p>
    </section>
  );
}

// A reviewer quote belongs to its own round and revision. Never substitute the
// current checkout, or attribute a command to a finding based on its title.
function findingKey(item: FlowFinding) {
  return JSON.stringify([item.id, item.lane, item.round, item.commit]);
}

function FindingEvidence({ run, readOnly, findings, showFinding, listedCount }: {
  run: FlowRunPage;
  readOnly?: boolean;
  findings: FlowFinding[];
  showFinding?: (index: number) => void;
  listedCount?: number;
}) {
  const counts = new Map<string, number>();
  for (const finding of findings) counts.set(finding.id, (counts.get(finding.id) ?? 0) + 1);
  const unique = findings.slice(0, listedCount).filter((item) => item.id?.trim() && counts.get(item.id) === 1);
  return unique.length ? <EvidencePicker run={run} readOnly={readOnly} items={unique} showFinding={showFinding ? (item) => showFinding(findings.indexOf(item)) : undefined} /> : null;
}

function EvidencePicker({ run, readOnly, items: findings, showFinding }: {
  run: FlowRunPage;
  readOnly?: boolean;
  items: FlowFinding[];
  showFinding?: (item: FlowFinding) => void;
}) {
  const [selected, select] = useState(() => returningFinding(run) ?? findingKey(findings[0]!));
  const sectionRef = useRef<HTMLElement>(null);
  const prevRef = useRef<HTMLButtonElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  const pendingEndpointFocus = useRef<"prev" | "next" | null>(null);
  const keys = findings.map(findingKey);
  const index = keys.indexOf(selected);
  const item = findings[index];

  useLayoutEffect(() => {
    const pending = pendingEndpointFocus.current;
    if (!pending) return;
    pendingEndpointFocus.current = null;
    const active = document.activeElement;
    const stayedOnDisabled =
      (pending === "prev" && active === nextRef.current && Boolean(nextRef.current?.disabled))
      || (pending === "next" && active === prevRef.current && Boolean(prevRef.current?.disabled));
    const dropped = !active || active === document.body || active === document.documentElement;
    if (!dropped && !stayedOnDisabled) return;
    const opposite = pending === "prev" ? prevRef.current : nextRef.current;
    if (opposite && !opposite.disabled) {
      opposite.focus({ preventScroll: true });
      return;
    }
    sectionRef.current?.querySelector<HTMLElement>("button:not(:disabled), summary, a[href]")?.focus({ preventScroll: true });
  }, [index, keys.length]);

  if (!item) {
    return (
      <div className="rp-evidence-nav">
        <span role="status">This finding is no longer available.</span>
        {keys[0] !== selected && (
          <button className="btn btn-quiet" type="button" onClick={() => select(keys[0]!)}>Show first finding</button>
        )}
      </div>
    );
  }

  const move = (direction: "prev" | "next", button: HTMLButtonElement) => {
    const nextIndex = direction === "prev" ? index - 1 : index + 1;
    if (nextIndex < 0 || nextIndex >= keys.length) return;
    if (document.activeElement === button) {
      pendingEndpointFocus.current =
        direction === "next" && nextIndex === keys.length - 1
          ? "prev"
          : direction === "prev" && nextIndex === 0
            ? "next"
            : null;
    } else {
      pendingEndpointFocus.current = null;
    }
    select(keys[nextIndex]!);
  };

  const preview = cleanText(item.evidence ?? "", 640);
  const path = item.path && isClickableCrewPath(item.path) ? cleanText(item.path, 160) : "";
  const line = path && Number.isSafeInteger(item.line) && item.line > 0 ? " · line " + item.line : "";
  return (
    <section ref={sectionRef} aria-label="Review evidence">
      {keys.length > 1 && (
        <nav aria-label="Check evidence" className="rp-evidence-nav">
          <button ref={prevRef} className="btn btn-quiet" type="button" disabled={index === 0} onClick={(event) => move("prev", event.currentTarget)}>Previous</button>
          <span role="status">{index + 1} of {keys.length}</span>
          <button ref={nextRef} className="btn btn-quiet" type="button" disabled={index === keys.length - 1} onClick={(event) => move("next", event.currentTarget)}>Next</button>
        </nav>
      )}
      <dl className="rp-proof-rows" aria-live="polite" aria-atomic="true">
        <div className="rp-proof-row">
          <dt>Check</dt>
          <dd>
            {showFinding ? (
              <button className="rp-file-link" type="button" onClick={() => showFinding(item)}>
                Show finding · {cleanText(item.id, 100)}
              </button>
            ) : <b>{cleanText(item.claim, 200) || "Reviewer finding"}</b>}
          </dd>
        </div>
        <div className="rp-proof-row">
          <dt>Evidence</dt>
          <dd>
            <b>{preview ? "Saved preview" + (path ? " · " + path + line : "") : "Preview unavailable."}</b>
            {preview && <p>{preview}</p>}
            <details key={selected} className="rp-evidence-detail">
              <summary>Open check</summary>
              <p>{cleanText(item.lane, 80)} · Round {item.round} · {isHead(item.commit) ? shortHead(item.commit) : "Commit not recorded"}</p>
              <p>Finding {cleanText(item.id, 100)}</p>
            </details>
          </dd>
        </div>
      </dl>
      {!readOnly && run.follow_up && (
        <DraftFollowUp key={JSON.stringify([run.follow_up, item])} run={run} item={item} findingKey={selected} />
      )}
    </section>
  );
}
