import { Fragment, useState } from "react";
import type { FlowLaneDetail } from "../../../../generated/FlowLaneDetail";
import { useFlowLane } from "./useFlow";
import "./flow-live.css";

/** The file a repository's review rules live in, as the design names it (Crew Designs, frames `lane-rules`, `lane-locked`). */
const RULE_FILE = ".orbyn/crew.json";

/** Why there is no rule: the read's own three fixed reasons, in the person's words. */
const RULE_ABSENT: Record<string, string> = {
  no_checkout: "This task has no checkout, so the repository’s rules cannot be read.",
  no_base: "The commit this task started from is not recorded, so the repository’s rules cannot be read.",
  unreadable: "The repository’s rules could not be read this time; open this again.",
};

const ruleAbsent = (reason: string | null | undefined): string =>
  (reason ? RULE_ABSENT[reason] : undefined) ?? "There is no rule to read for this lane.";

/**
 * One reviewer lane's rule (Crew Designs, frames `lane-rules` and `lane-locked`): whether a rule in the repository named the
 * lane, whether that rule locks it, and the paths a rule names for it. The rule comes from
 * `GET /api/crew/flow/tasks/{id}/lanes?lane=<lane>`, which reads `.orbyn/crew.json` at the commit the work started from, so
 * it is asked for only when the person opens it: a task draws many lanes and none of them asks for its rule until then.
 * Nothing is drawn while reading, when the read fails, when the service has no lane read or when the lane is not the one
 * answered, the way the zoom's restart history behaves, so a row never claims a rule it was not told.
 */
export function LaneRule({ task, lane }: { task: string; lane: string }) {
  const [open, setOpen] = useState(false);
  return (
    <span className="fv-lane-rule">
      <button type="button" className="fv-off" aria-expanded={open} onClick={() => setOpen((was) => !was)}>
        {open ? "Hide rule" : "Rule"}
      </button>
      {open ? <RuleBody task={task} lane={lane} /> : null}
    </span>
  );
}

/** The rule as the read gives it: the file a rule lives in, whether one named and locked the lane, and the paths it names. */
function RuleBody({ task, lane }: { task: string; lane: string }) {
  const read = useFlowLane(task, lane);
  const detail: FlowLaneDetail | null = read.data;
  // A read that failed, is still on its way, or answered another lane says nothing about this one.
  if (!detail || detail.lane.lane !== lane) return null;
  if (!detail.rule) return <p className="fv-lane-facts">{ruleAbsent(detail.rule_absent)}</p>;
  const rule = detail.rule;
  return (
    <>
      <p className="fv-lane-facts">
        {rule.by_rule ? (
          <>
            Added by a repository rule in <code className="fv-path">{RULE_FILE}</code>.
          </>
        ) : (
          <>
            No rule in <code className="fv-path">{RULE_FILE}</code> names this lane: the review call asked for it.
          </>
        )}
      </p>
      {rule.locked ? <p className="fv-lane-facts">The rule locks this lane: it cannot be removed, and it keeps the lead tier.</p> : null}
      {rule.by_rule ? (
        <p className="fv-lane-facts">
          {rule.when_paths && rule.when_paths.length > 0 ? (
            <>
              Runs when the change touches{" "}
              {rule.when_paths.map((path, at) => (
                <Fragment key={path}>
                  {at > 0 ? " or " : ""}
                  <code className="fv-path">{path}</code>
                </Fragment>
              ))}
              .
            </>
          ) : (
            "The rule asks for this lane on every change."
          )}
        </p>
      ) : null}
    </>
  );
}
