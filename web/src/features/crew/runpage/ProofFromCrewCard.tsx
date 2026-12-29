import { Shield, ShieldAlert } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { FlowFinding } from "../../../generated/FlowFinding";
import type { FlowLane } from "../../../generated/FlowLane";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import { Button } from "../../../ui/controls";
import { useCrewFlag } from "../../../product/state/connection";
import { useFlowTask, useRunPage } from "../flow/live/useFlow";
import { useProof } from "./ProofBanners";
import { cleanText, proofOf, utc, type RunPagePull } from "./runExport";
import { provedOf, shortHead, staleOf } from "./stale";
import { useRunVerify } from "./useRunVerify";
import "./runpage.css";

const LIST_CAP = 50;

const cleanOrNull = (value: unknown, cap: number): string | null => {
  if (typeof value !== "string") return null;
  const cleaned = cleanText(value, cap);
  return cleaned === "" ? null : cleaned;
};

interface ProofSummary {
  commitShort: string | null;
  checksText: string;
  checksFailed: boolean;
  hasRunOrCounts: boolean;
  laneCount: number;
  vendorCount: number;
  engines: string[];
  sameEngine: boolean;
  sameEngineSecurityHigh: boolean;
  findingsCount: number;
  confirmedCount: number;
  fixedCount: number;
  openCount: number;
  notVerified: string[] | null;
  proved: ReturnType<typeof provedOf>;
  stale: ReturnType<typeof staleOf>;
}

function summarizeProof(
  detail: FlowTaskDetail | null,
  run: FlowRunPage | null,
  currentHead: string | null | undefined,
): ProofSummary {
  const row = detail && typeof detail.row === "object" && detail.row !== null ? detail.row : null;
  const cells = Array.isArray(row?.cells) ? row.cells : [];
  const checksCell = cells.find((cell) => cell && typeof cell === "object" && cell.stage === "checks");
  const rawRunChecks = Array.isArray(run?.checks) ? run.checks : null;
  const rawPull = run?.pull && typeof run.pull === "object" ? run.pull : null;
  const finished = run?.finished === true;

  const pullForStale: RunPagePull | null = rawPull
    ? {
        number: typeof rawPull.number === "number" && Number.isSafeInteger(rawPull.number) && rawPull.number > 0 ? rawPull.number : null,
        branch: cleanOrNull(rawPull.branch, 300),
        commit: cleanOrNull(rawPull.commit, 80),
        head: cleanOrNull(rawPull.head, 80),
        url: null,
        proof: proofOf(rawPull.proof, finished),
      }
    : null;

  const proved = provedOf(pullForStale, currentHead);
  const stale = proved ? null : staleOf(pullForStale, currentHead);

  const rawCommit = proved?.head ?? cleanOrNull(run?.commit, 80) ?? pullForStale?.head ?? pullForStale?.commit ?? null;
  const commitShort = rawCommit ? shortHead(rawCommit) : null;

  let passed: number | null = null;
  let total: number | null = null;
  let checksFailed = row?.state === "failed" || run?.state === "failed";

  if (proved) {
    total = proved.checks.length;
    passed = proved.checks.filter((check) => check.outcome === "pass").length;
    checksFailed = !proved.passed || proved.checks.some((check) => check.outcome === "fail" || check.outcome === "error");
  } else if (rawRunChecks && rawRunChecks.length > 0) {
    total = rawRunChecks.length;
    passed = rawRunChecks.filter((check) => check && check.outcome === "pass").length;
    checksFailed = rawRunChecks.some((check) => check && (check.outcome === "fail" || check.outcome === "error"));
  } else if (checksCell && typeof checksCell.passed === "number" && typeof checksCell.of === "number") {
    passed = checksCell.passed;
    total = checksCell.of;
    checksFailed = checksCell.state === "failed";
  }

  const checksText =
    passed !== null && total !== null
      ? `${passed} of ${total} passed${commitShort ? ` on ${commitShort}` : ""}`
      : commitShort
        ? `Commit ${commitShort}`
        : "No check results recorded";

  const lanes = Array.isArray(detail?.lanes)
    ? detail.lanes.filter((lane): lane is FlowLane => Boolean(lane && typeof lane === "object"))
    : [];
  const engines = [
    ...new Set(
      lanes
        .map((lane) => (typeof lane.engine === "string" ? cleanText(lane.engine, 60) : ""))
        .filter((engine) => engine !== ""),
    ),
  ];
  const sameEngine = lanes.some((lane) => lane.same_engine === true) || detail?.same_engine_security_high === true;
  const sameEngineSecurityHigh = detail?.same_engine_security_high === true;

  const findings = Array.isArray(detail?.findings)
    ? detail.findings.filter((finding): finding is FlowFinding => Boolean(finding && typeof finding === "object"))
    : [];
  const confirmedCount = findings.filter((finding) => finding.check === "confirmed").length;
  const fixedCount = findings.filter((finding) => finding.status === "fixed").length;
  const openCount = findings.filter((finding) => finding.status === "open").length;

  const rawNotVerified = Array.isArray(run?.not_verified) ? run.not_verified : null;
  const notVerified = rawNotVerified
    ? rawNotVerified
        .slice(0, LIST_CAP)
        .map((item) => cleanText(typeof item === "string" ? item : "", 300))
        .filter((item) => item !== "")
    : null;

  return {
    commitShort,
    checksText,
    checksFailed,
    hasRunOrCounts: (passed !== null && total !== null) || commitShort !== null,
    laneCount: lanes.length,
    vendorCount: engines.length,
    engines,
    sameEngine,
    sameEngineSecurityHigh,
    findingsCount: findings.length,
    confirmedCount,
    fixedCount,
    openCount,
    notVerified,
    proved,
    stale,
  };
}

export interface ProofFromCrewCardProps {
  taskId: string | null;
  runResolved: boolean;
  currentHead: string | null | undefined;
  onOpenRun(): void;
}

/**
 * PR Summary card ("Proof from Crew", `orbyn-designs#892`): summarizes Crew checks, reviewer lanes,
 * findings, unverified items, stale-head status, and on-demand local signature verification.
 */
export function ProofFromCrewCard({
  taskId,
  runResolved,
  currentHead,
  onOpenRun,
}: ProofFromCrewCardProps) {
  const crewPreview = useCrewFlag();
  const activeTaskId = crewPreview && typeof taskId === "string" ? taskId.trim() : "";
  const hasTask = activeTaskId !== "";

  const taskRead = useFlowTask(activeTaskId, hasTask);
  const runRead = useRunPage(activeTaskId, hasTask);
  const verify = useRunVerify(hasTask ? activeTaskId : null, null, runRead.data);
  const [notVerifiedOpen, setNotVerifiedOpen] = useState(false);

  useEffect(() => {
    setNotVerifiedOpen(false);
  }, [activeTaskId]);

  const detail = taskRead.data && typeof taskRead.data === "object" ? taskRead.data : null;
  const run = runRead.data && typeof runRead.data === "object" ? runRead.data : null;
  const summary = useMemo(() => summarizeProof(detail, run, currentHead), [detail, run, currentHead]);

  const proofRow = useMemo(
    () => ({
      id: activeTaskId,
      name: typeof detail?.row?.name === "string" ? cleanText(detail.row.name, 120) : "",
      state: typeof detail?.row?.state === "string" ? detail.row.state : "",
    }),
    [activeTaskId, detail?.row?.name, detail?.row?.state],
  );
  const proof = useProof(
    proofRow,
    () => void runRead.reload(),
    summary.stale ? currentHead : null,
    hasTask && detail?.row?.id === activeTaskId ? null : "Live task not available",
    summary.stale ? `Check ${summary.stale.now}` : "Run the checks again",
  );

  if (!crewPreview) return null;

  if (!hasTask) {
    if (!runResolved) return null;
    return (
      <section className="pull-card rp-pr-card rp-pr-none" aria-label="No proof from Crew">
        <div className="rp-pr-head">
          <span className="rp-pr-title">
            <Shield size={14} aria-hidden />
            <h3>No proof from Crew</h3>
          </span>
          <span className="rp-chip">Preview</span>
        </div>
        <p className="rp-muted">
          This pull request wasn't made by a crew, so there is nothing to verify here. You can still run Crew's checks on it.
        </p>
      </section>
    );
  }

  const isMismatch = verify.verifyView?.status === "mismatch";
  const isVerifyFailed = isMismatch || verify.verifyError !== null;
  const isVerified = verify.verifyView?.status === "verified";
  const isUnsigned = verify.verifyView?.status === "unsigned";
  const bothError = taskRead.status === "error" && !detail && runRead.status === "error" && !run;
  const bothLoading = !bothError && !detail && !run && (taskRead.status === "loading" || runRead.status === "loading");
  const bothNotFound =
    bothError &&
    taskRead.error instanceof ApiFailure &&
    taskRead.error.status === 404 &&
    runRead.error instanceof ApiFailure &&
    runRead.error.status === 404;

  return (
    <section
      className={`pull-card rp-pr-card${isVerifyFailed ? " rp-pr-card-bad" : ""}`}
      aria-label="Proof from Crew"
    >
      <div className="rp-pr-head">
        <span className="rp-pr-title">
          {isVerifyFailed ? <ShieldAlert size={14} aria-hidden /> : <Shield size={14} aria-hidden />}
          <h3>Proof from Crew</h3>
        </span>
        <div className="rp-pr-pills">
          <span className="rp-chip">Preview</span>
          {isMismatch ? (
            <span className="rp-chip rp-pr-pill-bad">Proof does not match</span>
          ) : verify.verifyError ? (
            <span className="rp-chip rp-pr-pill-bad">Couldn't verify</span>
          ) : (
            <>
              {isVerified ? <span className="rp-chip rp-pr-pill-ok">Verified</span> : null}
              {summary.stale ? <span className="rp-chip rp-pr-pill-warn">Stale</span> : null}
              {summary.sameEngine ? <span className="rp-chip rp-pr-pill-warn">Same engine as author</span> : null}
            </>
          )}
        </div>
      </div>

      {isVerifyFailed ? (
        <div className="rp-pr-alert" role="alert">
          <p className="rp-pr-alert-title">
            {isMismatch ? "Proof does not match" : "Couldn't verify"}
          </p>
          <p className="rp-pr-alert-body">
            {isMismatch
              ? "The signature doesn't match the statement. The attestation may have been changed after it was made, or it was signed by a key this device doesn't know."
              : cleanText(verify.verifyError ?? "", 200)}
          </p>
          <div className="rp-pr-alert-actions">
            <Button
              small
              busy={verify.verifying}
              disabled={verify.disabled}
              onClick={() => void verify.verify()}
            >
              Check again
            </Button>
          </div>
        </div>
      ) : bothLoading ? (
        <p className="rp-muted">Loading proof…</p>
      ) : bothError ? (
        <p className="rp-muted">
          {bothNotFound
            ? "This run's details aren't available on this device."
            : "Couldn't load the proof summary."}
        </p>
      ) : (
        <>
          {summary.stale ? (
            <div className="rp-pr-stale" role="status">
              <p>
                New commits since this run: proof covers {summary.stale.proof}; pull request is now at {summary.stale.now}.
              </p>
              {proof.button}
            </div>
          ) : null}

          <dl className="rp-pr-rows">
            <div className="rp-pr-row">
              <dt>Checks</dt>
              <dd>
                <span className={summary.checksFailed ? "rp-fail" : undefined}>{summary.checksText}</span>
                {summary.hasRunOrCounts ? <span className="rp-muted"> · Run by Orbyn's code</span> : null}
              </dd>
            </div>

            <div className="rp-pr-row">
              <dt>Reviewers</dt>
              <dd>
                {summary.laneCount === 0 ? (
                  <span className="rp-muted">No reviewer lanes recorded</span>
                ) : (
                  <>
                    <span>
                      {summary.laneCount} {summary.laneCount === 1 ? "lane" : "lanes"}
                      {summary.vendorCount > 0
                        ? ` · ${summary.vendorCount} ${summary.vendorCount === 1 ? "vendor" : "vendors"} (${summary.engines.join(", ")})`
                        : ""}
                    </span>
                    {summary.sameEngine ? (
                      <span className="rp-pr-warn-note">
                        {summary.sameEngineSecurityHigh
                          ? "Same engine as author · Same-engine Security review raises this task to High risk."
                          : "Same engine as author"}
                      </span>
                    ) : null}
                  </>
                )}
              </dd>
            </div>

            <div className="rp-pr-row">
              <dt>Findings</dt>
              <dd>
                {summary.findingsCount === 0 ? (
                  <span className="rp-muted">No findings</span>
                ) : (
                  <span>
                    {summary.confirmedCount} confirmed · {summary.fixedCount} fixed · {summary.openCount} open
                  </span>
                )}
              </dd>
            </div>

            <div className="rp-pr-row">
              <dt>Not verified</dt>
              <dd>
                {summary.notVerified === null ? (
                  <span className="rp-muted">Not recorded</span>
                ) : summary.notVerified.length === 0 ? (
                  <span className="rp-muted">0 things were not verified</span>
                ) : (
                  <div className="rp-pr-not-verified-wrap">
                    <div className="rp-pr-not-verified-head">
                      <span>
                        {summary.notVerified.length}{" "}
                        {summary.notVerified.length === 1 ? "thing was not verified" : "things were not verified"}
                      </span>
                      <Button
                        small
                        aria-expanded={notVerifiedOpen}
                        onClick={() => setNotVerifiedOpen((prev) => !prev)}
                      >
                        {notVerifiedOpen ? "Hide" : "Show"}
                      </Button>
                    </div>
                    {notVerifiedOpen ? (
                      <ul className="rp-pr-not-verified">
                        {summary.notVerified.map((item, idx) => (
                          <li key={idx}>{item}</li>
                        ))}
                      </ul>
                    ) : null}
                  </div>
                )}
              </dd>
            </div>

            <div className="rp-pr-row">
              <dt>Signature</dt>
              <dd className="rp-verify-row">
                <Button
                  small
                  busy={verify.verifying}
                  disabled={verify.disabled}
                  onClick={() => void verify.verify()}
                >
                  Verify
                </Button>
                {isVerified && verify.verifyView ? (
                  <span className="rp-verify-ok" role="status">
                    Verified · signed at{" "}
                    {verify.verifyView.signedAt ? utc(verify.verifyView.signedAt) : "this device"}
                  </span>
                ) : isUnsigned ? (
                  <span className="rp-muted" role="status">
                    Not signed on this device
                  </span>
                ) : (
                  <span className="rp-muted">Verify this device's signature</span>
                )}
              </dd>
            </div>
          </dl>
        </>
      )}

      {proof.status}
      {proof.dialog}

      <div className="rp-pr-actions">
        <Button small onClick={onOpenRun}>
          Open the full report
        </Button>
      </div>

      <div className="rp-pr-foot rp-muted">
        <span>This is a summary of what Crew checked, not a review.</span>
        <span>Workers run as you, with your machine's permissions.</span>
      </div>
    </section>
  );
}
