// Client-only run-proof view model (Pass 643 proof detail / stale / narrow; owner D2 client `proofSummary`).
//
// Built only from existing reads and the explicit verify response: no contract change, no new
// ledger/table, no server call here. Scenario/input/grant freshness and the local incomplete
// report are deferred (design-ahead); this model never claims them. Green appears only when the
// proof is Fresh on the pull request's current head AND this device verified it.
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import { cleanText, proofOf, utc } from "../runExport";
import { isHead, sameHead, shortHead } from "../stale";
import type { VerifyView } from "../useRunVerify";

export const SIGN_FINAL_ONLY = "Run proof is signed only for the final task (the server signs only the final work task)";
export const LIVE_ABSENT_REASON = "Live task not on this device";

export type ProofState = "fresh" | "stale" | "unknown";
export type ProofVerifyState = "verified" | "mismatch" | "unsigned" | "error" | "idle";

export interface ProofCheckView {
  label: string;
  outcome: string;
  passed: boolean;
  failed: boolean;
  exitCode: number | null;
  proves: string;
  commit: string | null;
}

export interface ProofSummaryInput {
  detail: FlowTaskDetail;
  run: FlowRunPage | null;
  /** The pull request's head now, from the pull request page's read; null/undefined when unread. */
  currentHead: string | null | undefined;
  gates?: FlowTaskGates | null;
  /** Explicit verify result; null/undefined until the person clicks Verify. */
  verify?: VerifyView | null;
  verifyError?: string | null;
  /** `SessionContextAttempt.brief_digest` when a caller can join it; otherwise null -> Not recorded. */
  briefDigest?: string | null;
  /** Goal acceptance when an existing caller has it; otherwise null -> Not recorded. */
  goalAcceptance?: string | null;
  liveTaskAbsent?: boolean;
}

export interface ProofSummary {
  taskName: string;
  title: string;
  state: ProofState;
  green: boolean;
  final: boolean;
  canSign: boolean;
  verifyDisabledReason: string | null;
  verifyState: ProofVerifyState;
  signedAt: string | null;
  signedDisplay: string | null;
  signedText: string;
  verifyClass: string;
  claimPassed: boolean;
  claimFailed: boolean;
  claimStatus: "passed" | "failed" | "not-passed" | "no-checks" | "not-final";
  verifiedPill: string;
  claimHeadSmall: string;
  claimTitle: string;
  claimDetail: string;
  checks: ProofCheckView[];
  checkLabels: string[];
  passedCount: number;
  totalChecks: number;
  checksText: string;
  lanesText: string;
  findingsText: string;
  openFindingsText: string;
  reviewGate: string;
  gateCount: number;
  gatesText: string;
  mergeGateText: string;
  notVerifiedText: string;
  receiptText: string;
  receiptNote: string;
  inputs: {
    goalAcceptance: string;
    briefPurpose: string;
    checks: string;
    briefDigest: string;
    scenario: string;
  };
  commitText: string;
  treeText: string;
  cleanText: string;
  environmentText: string;
  commitNote: string;
  bindText: string;
  bannerTone: "good" | "warn" | "muted";
  bannerTitle: string;
  bannerBody: string;
  bannerNote: string;
  freshnessTitle: string;
  freshnessNote: string;
  recordedAt: string | null;
  recordedText: string;
  sourcesText: string;
  activityHref: string;
  checksHref: string;
  pullUrl: string | null;
}

const FINAL_STATES = new Set(["passed", "failed", "stopped", "cancelled"]);

/** Whether the task is final. The server signs only the final work task's result; non-work/final tasks return unsigned from verify and are never treated as green here. */
export function isFinalProofTask(detail: FlowTaskDetail, run: FlowRunPage | null): boolean {
  return run ? run.finished === true : FINAL_STATES.has(detail.row.state);
}

function shortDigest(value: string | null | undefined): string | null {
  const digest = cleanText(value ?? "", 128);
  if (digest === "") return null;
  return digest.length > 8 ? `${digest.slice(0, 8)}…` : digest;
}

function validProofAt(at: unknown): string | null {
  if (typeof at !== "string" || at.trim() === "") return null;
  return Number.isNaN(Date.parse(at)) ? null : utc(at);
}

function checkViews(run: FlowRunPage | null, final: boolean): ProofCheckView[] {
  const stored = proofOf(run?.pull?.proof ?? null, final);
  if (stored) {
    return stored.checks.slice(0, 50).map((one) => ({
      label: one.command,
      outcome: one.outcome,
      passed: one.outcome === "pass",
      failed: one.outcome === "fail" || one.outcome === "error",
      exitCode: one.exitCode,
      proves: one.proves,
      commit: one.commit,
    }));
  }
  const raw = Array.isArray(run?.checks) ? run!.checks : [];
  return raw.slice(0, 50).map((one, index) => {
    const label = cleanText(one?.label ?? "", 80) || `Check ${index + 1}`;
    const outcome = cleanText(one?.outcome ?? "", 40) || "Not recorded";
    const proves = cleanText(one?.proves ?? "", 200) || (final ? "Not recorded" : "Withheld until the task is final");
    return {
      label,
      outcome,
      passed: outcome === "pass",
      failed: outcome === "fail" || outcome === "error",
      exitCode: typeof one?.exit_code === "number" && Number.isSafeInteger(one.exit_code) ? one.exit_code : null,
      proves,
      commit: typeof one?.commit === "string" && isHead(one.commit) ? shortHead(one.commit) : null,
    };
  });
}

export function proofSummary(input: ProofSummaryInput): ProofSummary {
  const { detail, run, currentHead, gates = null, verify = null, verifyError = null, liveTaskAbsent = false } = input;
  const final = isFinalProofTask(detail, run);
  const taskId = detail.row.id.trim();
  const taskName = cleanText(detail.row.name ?? "", 120) || "this task";
  const stored = proofOf(run?.pull?.proof ?? null, final);
  const rawPull = run?.pull && typeof run.pull === "object" ? run.pull : null;
  const receiptHeadRaw = stored?.head ?? rawPull?.head ?? rawPull?.commit ?? run?.commit ?? null;
  const receiptHead = isHead(receiptHeadRaw) ? receiptHeadRaw : null;
  const headNow = isHead(currentHead) ? currentHead : null;
  const state: ProofState =
    receiptHead === null || headNow === null ? "unknown" : sameHead(receiptHead, headNow) ? "fresh" : "stale";
  const receiptShort = receiptHead === null ? null : shortHead(receiptHead);
  const nowShort = headNow === null ? null : shortHead(headNow);

  const checks = checkViews(run, final);
  const total = checks.length;
  const passed = checks.filter((one) => one.passed);
  const passedCount = passed.length;
  const failedCount = checks.filter((one) => one.failed).length;
  const checkLabels = passed.map((one) => one.label);
  const checksText =
    total === 0
      ? "No checks recorded"
      : failedCount === 0 && passedCount === total
        ? `${passedCount} ${passedCount === 1 ? "check" : "checks"} passed`
        : `${passedCount} of ${total} checks passed`;
  const checksLabelText =
    total === 0
      ? "No checks recorded"
      : failedCount === 0 && passedCount === total
        ? `${passedCount} passed`
        : `${passedCount} of ${total} passed`;

  const lanes = Array.isArray(detail.lanes) ? detail.lanes.filter((lane) => lane && typeof lane === "object") : [];
  const engines = [
    ...new Set(
      lanes
        .map((lane) => (typeof lane.engine === "string" ? cleanText(lane.engine, 40) : ""))
        .filter((engine) => engine !== ""),
    ),
  ];
  const laneCount = lanes.length;
  const laneFailed = lanes.some((lane) => lane.state === "failed" || lane.state === "fail");
  const laneAllPassed = laneCount > 0 && lanes.every((lane) => lane.state === "passed");
  const gateWord = laneFailed ? "Fail" : laneAllPassed ? "Pass" : "Recorded";
  const lanesText = laneCount === 0 ? "No reviewer lanes recorded" : `${laneCount} ${laneCount === 1 ? "lane" : "lanes"}${engines.length ? ` (${engines.join(", ")})` : ""}`;
  const reviewGate = laneCount === 0 ? "No reviewer lanes recorded" : `${lanesText} ${gateWord}`;

  const findings = Array.isArray(detail.findings) ? detail.findings.filter((one) => one && typeof one === "object") : [];
  const confirmed = findings.filter((one) => one.check === "confirmed").length;
  const open = findings.filter((one) => one.status === "open").length;
  const findingsText = findings.length === 0 ? "0 findings" : `${findings.length} findings (${confirmed} confirmed, ${open} open)`;
  const openFindingsText = `${open} open finding${open === 1 ? "" : "s"}`;

  const gateRows = Array.isArray(gates?.gates) ? gates!.gates : [];
  const detailGates = Array.isArray(detail.gates) ? detail.gates : [];
  const gateCount = gateRows.length > 0 ? gateRows.length : detailGates.length;
  const gatesText = gateCount === 0 ? "Not recorded" : `${gateCount} gate provenance ${gateCount === 1 ? "row" : "rows"} recorded`;
  const mergeState = detail.merge && typeof detail.merge.state === "string" ? cleanText(detail.merge.state, 40) : "";
  const mergeGateText = mergeState !== "" ? `Merge: ${mergeState}` : "Merge gate: Not opened";

  const rawNotVerified = Array.isArray(run?.not_verified) ? run!.not_verified : null;
  const notVerified = rawNotVerified
    ? rawNotVerified
        .slice(0, 50)
        .map((item) => cleanText(typeof item === "string" ? item : "", 300))
        .filter((item) => item !== "")
    : null;
  const notVerifiedText = notVerified === null ? "Not recorded" : notVerified.length === 0 ? "None recorded" : notVerified.join("; ");

  const storedPassed = stored?.passed ?? null;
  const hasChecks = total > 0;
  const claimPassed = hasChecks && failedCount === 0 && (storedPassed !== null ? storedPassed : final && passedCount === total);
  const claimFailed = hasChecks && (failedCount > 0 || (storedPassed !== null ? !storedPassed : final && passedCount < total));
  const claimStatus: ProofSummary["claimStatus"] = !hasChecks
    ? "no-checks"
    : storedPassed === null && !final
      ? "not-final"
      : claimPassed
        ? "passed"
        : claimFailed
          ? "failed"
          : "not-passed";
  const claimWord =
    claimStatus === "passed"
      ? "Passed"
      : claimStatus === "failed"
        ? "Failed"
        : claimStatus === "not-passed"
          ? "Not passed"
          : claimStatus === "not-final"
            ? "Not final"
            : "No checks recorded";

  const verifyState: ProofVerifyState = verifyError !== null && verifyError !== ""
    ? "error"
    : verify?.status === "verified"
      ? "verified"
      : verify?.status === "mismatch"
        ? "mismatch"
        : verify?.status === "unsigned"
          ? "unsigned"
          : "idle";
  const signedAt = verifyState === "verified" ? verify?.signedAt ?? null : null;
  const signedDisplay = signedAt === null ? null : validProofAt(signedAt);
  const canSign = final && !liveTaskAbsent && taskId !== "";
  const verifyDisabledReason = !final ? SIGN_FINAL_ONLY : liveTaskAbsent ? LIVE_ABSENT_REASON : null;
  const verified = verifyState === "verified";
  // Green only when the receipt is Fresh on the current head, recorded as passed, verified on this device, and final.
  const green = state === "fresh" && verified && final && claimPassed;
  const verifyClass = verified
    ? green
      ? "rp-verify-ok"
      : "rp-muted"
    : verifyState === "mismatch" || verifyState === "error"
      ? "rp-verify-bad"
      : "rp-muted";
  const signedText = verified
    ? green
      ? `Run proof: Verified on this device (signed_at ${signedDisplay ?? "this device"})`
      : !final
        ? `Run proof: Verified on this device (signed_at ${signedDisplay ?? "this device"}); the task is not final`
        : state === "fresh"
          ? `Run proof: Verified on this device (signed_at ${signedDisplay ?? "this device"}); ${claimFailed ? "the recorded checks did not pass" : "no checks were recorded"}`
          : `Run proof signed on this device (signed_at ${signedDisplay ?? "this device"}); historical only, not verified for the current head`
    : verifyState === "mismatch"
      ? "Proof does not match"
      : verifyState === "unsigned"
        ? "Not signed on this device"
        : verifyState === "error"
          ? verifyError ?? "Couldn’t verify"
          : !final
            ? SIGN_FINAL_ONLY
            : liveTaskAbsent
              ? LIVE_ABSENT_REASON
              : "Not verified on this device yet";
  const verifiedPill = green
    ? "Run proof"
    : verified
      ? !final
        ? "Verified · not final"
        : state === "fresh"
          ? claimFailed
            ? "Verified · failed"
            : "Verified · no checks"
          : "Verified (historical)"
      : "Not verified";

  const goalAcceptance = cleanText(input.goalAcceptance ?? "", 200);
  const briefPurpose = cleanText(detail.brief?.purpose ?? "", 240);
  const digest = shortDigest(input.briefDigest);
  const scenarioNote = "design-ahead read-only projection (not evaluated in this slice)";

  const headForClaim = receiptShort ?? "Unknown";
  const claimBase = `${total} ${total === 1 ? "check" : "checks"} · ${laneCount} reviewer ${laneCount === 1 ? "lane" : "lanes"}`;
  const claimHeadSmall =
    state === "fresh"
      ? `Claim: ${claimWord} for the current head ${headForClaim} · ${claimBase}`
      : state === "stale"
        ? `Historical claim: ${claimWord} for ${headForClaim} · ${claimBase}`
        : `Claim for ${headForClaim}: ${claimWord} · ${claimBase}`;
  const claimTitle =
    state === "fresh"
      ? claimPassed
        ? green
          ? `Verified on current head ${headForClaim}`
          : `Passed on current head ${headForClaim} (not yet verified on this device)`
        : claimFailed
          ? `Failed on current head ${headForClaim}`
          : claimStatus === "no-checks"
            ? `No checks recorded on current head ${headForClaim}`
            : `Not final · claim recorded on current head ${headForClaim}`
      : state === "stale"
        ? claimPassed
          ? `Passed on ${headForClaim} (historical)`
          : claimFailed
            ? `Failed on ${headForClaim} (historical)`
            : claimStatus === "no-checks"
              ? `No checks recorded on ${headForClaim} (historical)`
              : `Not final claim for ${headForClaim} (historical)`
        : claimFailed
          ? "Failed receipt · current head Unknown"
          : "Claim incomplete · current head Unknown";
  const claimAcceptance =
    goalAcceptance === ""
      ? "acceptance Not recorded"
      : claimStatus === "passed"
        ? `acceptance met: ${goalAcceptance}`
        : claimStatus === "failed"
          ? `acceptance not met: ${goalAcceptance}`
          : "acceptance not recorded";
  const claimDetail = [checksText, lanesText, openFindingsText, claimAcceptance].join(" · ");

  const bannerTone: ProofSummary["bannerTone"] = state === "fresh" ? (green ? "good" : claimFailed ? "warn" : "muted") : state === "stale" ? "warn" : "muted";
  const bannerTitle =
    state === "fresh"
      ? `Fresh on the current head ${receiptShort}.`
      : state === "stale"
        ? `Stale · this pull request is now at ${nowShort}; the run-proof receipt covers ${receiptShort}.`
        : "Unknown · the current head cannot be read.";
  const bannerBody =
    state === "fresh"
      ? green
        ? `Run proof: Verified on this device (signed_at ${signedDisplay ?? "this device"}); signed only for the final work task.`
        : verified
          ? `Run proof: Verified on this device (signed_at ${signedDisplay ?? "this device"}); ${claimFailed ? "the recorded checks did not pass" : "no checks were recorded"}. A verified receipt is not a pass claim.`
          : claimFailed
            ? "The recorded checks did not pass. Verify on this device signs the final work task’s result; a failed receipt is never a pass."
            : claimStatus === "no-checks"
              ? "No checks were recorded; this is not a pass claim."
              : claimStatus === "not-final"
                ? "This task is not final; run proof signs only the final work task."
                : "Verify on this device to sign the run proof; a fresh but unverified receipt is not a green claim."
      : state === "stale"
        ? `The checks below are historical and are not relabelled current. The run proof does not cover ${nowShort}.`
        : "Never shown as Fresh; missing current head stays Unknown/Unverified, never a pass.";
  const bannerNote = state === "fresh" ? "Check and review receipts stay separate." : state === "stale" ? "Historical receipts are retained; a new proof on the current head is a separate check." : "Current head read from the pull request: Unknown.";

  const freshnessTitle =
    state === "fresh"
      ? `Fresh · current head ${receiptShort} matches the proof head; scenario/input/grant freshness is a design-ahead read-only projection; task ${final ? "final" : "not final"}`
      : state === "stale"
        ? `Stale · head moved`
        : "Unknown · current head unread";
  const freshnessNote =
    state === "stale"
      ? `Current head ${nowShort} differs from the receipt’s ${receiptShort}; stale. A missing/unreadable current head shows Unknown — never Fresh. Scenario/input/grant and other input-read freshness are design-ahead, not evaluated in this slice.`
      : `Current head read from the pull request: ${nowShort ?? "Unknown"}. A missing/unreadable current head shows Unknown — never Fresh. Changing the head invalidates freshness; scenario/input/grant and other input-read freshness are design-ahead, not evaluated in this slice.`;

  const proofAt = validProofAt(run?.pull?.proof?.at);
  const recordedText = proofAt === null ? "Run proof recording: Not recorded" : `Run proof recorded ${proofAt} · local only · original receipts immutable`;

  const rawPullUrl = typeof rawPull?.url === "string" ? cleanText(rawPull.url, 300) : "";
  const pullUrl = /^https?:\/\/[^\s]+$/.test(rawPullUrl) ? rawPullUrl : null;
  const activityHref = `#/crew/activity${taskId ? `?task=${encodeURIComponent(taskId)}` : ""}`;

  return {
    taskName,
    title: `Run proof · ${taskName}`,
    state,
    green,
    final,
    canSign,
    verifyDisabledReason,
    verifyState,
    signedAt,
    signedDisplay,
    signedText,
    verifyClass,
    claimPassed,
    claimFailed,
    claimStatus,
    verifiedPill,
    claimHeadSmall,
    claimTitle,
    claimDetail,
    checks,
    checkLabels,
    passedCount,
    totalChecks: total,
    checksText,
    lanesText,
    findingsText,
    openFindingsText,
    reviewGate,
    gateCount,
    gatesText,
    mergeGateText,
    notVerifiedText,
    receiptText: `Checks: ${checksLabelText}${checkLabels.length > 0 ? ` (${checkLabels.join(", ")})` : ""} · Review gate: ${reviewGate} · ${findingsText}`,
    receiptNote: `Check commands and proves are shown only once the task is final; this run proof covers the ${final ? "final work task" : "task before it is final"}. Run proof signs only the final work task; check and review receipts are separate and are not individually device-signed.`,
    inputs: {
      goalAcceptance: goalAcceptance === "" ? "Not recorded" : goalAcceptance,
      briefPurpose: briefPurpose === "" ? "Not recorded" : briefPurpose,
      checks: total > 0 ? checks.map((one) => one.label).join(", ") : "Not recorded",
      briefDigest: digest === null ? "Not recorded" : digest,
      scenario: scenarioNote,
    },
    commitText: `Commit ${receiptShort ?? "Not recorded"}`,
    treeText: "Not recorded for this task",
    cleanText: "Not recorded",
    environmentText: "Not recorded for this check",
    commitNote:
      "Ordinary task Evidence records commit, command, outcome, log hash and artifacts; it does not record a tree id, clean flag or environment digest. Comparison RunnerTree fields (commit, tree, tree_digest, clean, workspace, binary_digest, ui_digest) are not joined in this slice; if a comparison record exists, those fields come only from that record. Not recorded is never inferred or filled with a passing value.",
    bindText: `Run proof binds commit ${receiptShort ?? "Unknown"} + brief_digest + evidence IDs.`,
    bannerTone,
    bannerTitle,
    bannerBody,
    bannerNote,
    freshnessTitle,
    freshnessNote,
    recordedAt: proofAt,
    recordedText,
    sourcesText:
      "Sources: immutable check Evidence rows, verification and review gates, the device-signed run proof (final work task only: brief_digest + result + commit + evidence IDs; signed_at), and existing goal/PR reads. Scenario/input/grant freshness and the local incomplete report are deferred; no new ledger or table; local only, nothing uploaded.",
    activityHref,
    checksHref: "#rp-checks",
    pullUrl,
  };
}

