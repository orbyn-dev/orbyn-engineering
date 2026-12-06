import type { FlowFinding } from "../../../../generated/FlowFinding";
import type { FlowLaneDetail } from "../../../../generated/FlowLaneDetail";
import type { FlowLaneRule } from "../../../../generated/FlowLaneRule";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { findingLifecycleBadge, findingStatusWord } from "../../map/model";
import { laneWord, plain, shortCommit } from "./model";
import { useFlowLane } from "./useFlow";
import "./flow-live.css";

const RULE_FILE = ".orbyn/crew.json";

const DIFF_ABSENT: Record<string, string> = {
  no_commit: "This lane has no recorded commit yet, so there is no change to read.",
  no_checkout: "This task has no checkout, so there is no change to read.",
  no_base: "The commit this task started from is not recorded, so there is no change to read.",
  unreadable: "The checkout could not be read this time; ask again.",
};

const noDiff = (reason: string | null | undefined): string =>
  (reason ? DIFF_ABSENT[reason] : undefined) ?? "There is no change to read.";

const RULE_ABSENT: Record<string, string> = {
  no_checkout: "This task has no checkout, so the repository’s rules cannot be read.",
  no_base: "The commit this task started from is not recorded, so the repository’s rules cannot be read.",
  unreadable: "The repository’s rules could not be read this time; open this again.",
};

const ruleAbsent = (reason: string | null | undefined): string =>
  (reason ? RULE_ABSENT[reason] : undefined) ?? "There is no rule to read for this lane.";

function lifecycleNote(finding: Pick<FlowFinding, "check" | "status" | "blocks">): string | null {
  if (finding.status === "dismissed") return "Resolved";
  if (finding.check === "confirmed") {
    return finding.blocks ? "Blocks · loops back to Build" : "Blocks";
  }
  if (finding.check === "unconfirmed") return "Does not block";
  return null;
}

/**
 * One reviewer lane in full (Crew Designs, frames `lane-anatomy`, `lane-rules`, `lane-finding-states`):
 * what the lane ran on, what it was given (read-only checkout, purpose, diff summary, check outcomes,
 * and no author transcript), the repository rules that asked for it, and the findings it filed with
 * their lifecycle state pills. Strictly read-only: no commit, dismiss, or add actions.
 */
export function LaneDetail({ id, lane, name, onBack }: { id: string; lane: string; name?: string; onBack(): void }) {
  const read = useFlowLane(id, lane);
  const missing = read.error?.status === 404;
  const mismatch = read.data && read.data.lane.lane !== lane;

  return (
    <section className="fv-body fv-zoom" aria-label={`Lane ${lane}`}>
      <div className="fv-crumb">
        <Button small onClick={onBack}>Task</Button>
        <h2 tabIndex={-1} data-page-title>{lane}</h2>
        {name ? <span className="fv-muted">{name}</span> : null}
      </div>
      {read.status === "loading" ? <Loading label="Reading this reviewer lane" rows={4} /> : null}
      {read.status === "error" && !read.data ? (
        missing ? (
          <>
            <Empty title="This lane isn’t available" />
            <p className="fv-muted">This reviewer lane did not run on this task or this service has no lane read.</p>
          </>
        ) : (
          <ErrorState title="Can’t read this lane" failure={read.error} onRetry={() => void read.reload()} />
        )
      ) : null}
      {mismatch ? (
        <Empty title="This lane isn’t available" />
      ) : read.data ? (
        <LaneDetailBody detail={read.data} />
      ) : null}
    </section>
  );
}

function LaneDetailBody({ detail }: { detail: FlowLaneDetail }) {
  const { lane, given, rule, rule_absent: ruleMissing, findings, truncated } = detail;
  const commit = given.commit ?? lane.commit ?? null;
  const engineModel = [lane.engine, lane.model].filter(Boolean).join(" · ");

  return (
    <>
      {truncated ? (
        <p className="fv-note" role="note">
          A list of this lane was cut at its cap; the newest are shown.
        </p>
      ) : null}

      <div className="fv-two">
        <section className="fv-box" aria-label="Lane anatomy">
          <div className="fv-lane-head">
            <h3>{lane.lane}</h3>
            <span className="fv-badge">{plain(lane.state)}</span>
            <span className="fv-n">{laneWord(lane)}</span>
          </div>
          <div className="fv-lane-pills">
            {given.read_only_checkout && commit ? (
              <span className="fv-badge">read {shortCommit(commit)}</span>
            ) : commit ? (
              <span className="fv-badge">read {shortCommit(commit)}</span>
            ) : null}
            {given.read_only_checkout ? (
              <span className="fv-badge">Read-only checkout</span>
            ) : null}
            {lane.tier ? <span className="fv-badge">{lane.tier} tier</span> : null}
            {lane.same_engine === true ? (
              <span className="fv-badge">Same engine as author</span>
            ) : lane.same_engine === false ? (
              <span className="fv-badge">Different engine from the author</span>
            ) : null}
          </div>
          <dl>
            {engineModel ? (
              <>
                <dt>Reviewer</dt>
                <dd>{engineModel}</dd>
              </>
            ) : null}
            {lane.tier ? (
              <>
                <dt>Tier</dt>
                <dd>{lane.tier}</dd>
              </>
            ) : null}
            <dt>Round</dt>
            <dd>Round {lane.round}</dd>
            {lane.same_engine_allowed_by ? (
              <>
                <dt>Same engine</dt>
                <dd>
                  {lane.same_engine_allowed_by === "autopilot_full"
                    ? "Autopilot Full: no other vendor is signed in. Separate lead-tier run. High risk."
                    : "Allowed by you, once. Separate read-only run."}
                </dd>
              </>
            ) : null}
          </dl>

          <div className="fv-lane-given">
            <h4>What this lane was given</h4>
            <dl>
              <dt>Purpose</dt>
              <dd>{given.purpose}</dd>
              <dt>Diff</dt>
              <dd>
                {given.diff ? (
                  <>
                    {given.diff.files_total} {given.diff.files_total === 1 ? "file" : "files"} · +{given.diff.added} −{given.diff.removed}{" "}
                    <span className="fv-muted">from <code className="fv-path">{shortCommit(given.diff.base)}</code></span>
                  </>
                ) : (
                  <span className="fv-muted">{noDiff(given.diff_absent)}</span>
                )}
              </dd>
              <dt>Checks</dt>
              <dd>
                {given.checks_passed != null && given.checks_of != null
                  ? `${given.checks_passed} of ${given.checks_of} checks passed`
                  : "No checks recorded"}
              </dd>
            </dl>
            {!given.author_transcript_shared ? (
              <p className="fv-lane-transcript">Author transcript not shared</p>
            ) : null}
          </div>
        </section>

        <section className="fv-box" aria-label="Lane rules">
          <h3>Lane rules</h3>
          <LaneRulesCard rule={rule ?? null} ruleAbsentReason={ruleMissing ?? null} />
        </section>
      </div>

      <section className="fv-sec" aria-label="Lane findings">
        <h3>Findings</h3>
        {findings.length === 0 ? (
          <p className="fv-muted">No findings.</p>
        ) : (
          <ul className="fv-finds">
            {findings.map((finding) => (
              <LaneFindingRow key={finding.id} finding={finding} />
            ))}
          </ul>
        )}
      </section>
    </>
  );
}

function LaneRulesCard({ rule, ruleAbsentReason }: { rule: FlowLaneRule | null; ruleAbsentReason: string | null }) {
  if (!rule) {
    return <p className="fv-muted">{ruleAbsent(ruleAbsentReason)}</p>;
  }
  const entries = rule.rules ?? [];
  if (entries.length > 0) {
    return (
      <ul className="fv-lane-rules-list">
        {entries.map((entry, idx) => (
          <li key={`${entry.title}:${entry.source_path}:${idx}`} className="fv-lane-rule-item">
            <div className="fv-lane-rule-head">
              <b>{entry.title}</b>
              <code className="fv-path">{entry.source_path}</code>
              {entry.locked ? <span className="fv-badge">Locked</span> : null}
            </div>
            <p className="fv-muted">
              {entry.when_paths && entry.when_paths.length > 0 ? (
                <>
                  When paths touch{" "}
                  {entry.when_paths.map((path, at) => (
                    <span key={path}>
                      {at > 0 ? ", " : ""}
                      <code className="fv-path">{path}</code>
                    </span>
                  ))}
                </>
              ) : (
                "Applies on every change"
              )}
            </p>
          </li>
        ))}
      </ul>
    );
  }
  if (rule.by_rule) {
    return (
      <div className="fv-lane-rule-item">
        <div className="fv-lane-rule-head">
          <code className="fv-path">{RULE_FILE}</code>
          {rule.locked ? <span className="fv-badge">Locked</span> : null}
        </div>
        <p className="fv-muted">
          {rule.when_paths && rule.when_paths.length > 0
            ? `When paths touch ${rule.when_paths.join(", ")}`
            : "Applies on every change"}
        </p>
      </div>
    );
  }
  return (
    <p className="fv-muted">
      No repository rule in <code className="fv-path">{RULE_FILE}</code> names this lane; the review call asked for it.
    </p>
  );
}

function LaneFindingRow({ finding }: { finding: FlowFinding }) {
  const badge = findingLifecycleBadge(finding);
  const note = lifecycleNote(finding);
  return (
    <li className="fv-find">
      <div className="fv-find-top">
        <span className="fv-badge">{finding.severity}</span>
        <b>{finding.claim}</b>
        <span className={badge.tone === "err" ? "fv-st fv-st-err" : "fv-st"}>{badge.text}</span>
      </div>
      <code className="fv-path">
        {finding.path}
        {finding.line > 0 ? `:${finding.line}` : ""}
      </code>
      {finding.evidence ? <p className="fv-find-evidence">{finding.evidence}</p> : null}
      <small className="fv-muted">
        round {finding.round} · {findingStatusWord(finding.status)}
        {note ? ` · ${note}` : ""}
      </small>
    </li>
  );
}
