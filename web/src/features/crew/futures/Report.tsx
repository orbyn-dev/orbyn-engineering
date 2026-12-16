import { useState, type ReactNode } from "react";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { Button } from "../../../ui/controls";
import { behaviors } from "./labels";

type Data = Record<string, unknown>;
const object = (value: unknown): Data =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? value as Data : {};
const list = (value: unknown): unknown[] => Array.isArray(value) ? value : [];
const rows = (value: unknown): Data[] => list(value).map(object);
const text = (value: unknown) => typeof value === "string" ? value : "";
const friendly = (value: unknown): string => {
  if (value === null) return "Unavailable";
  if (typeof value === "number") return String(value);
  const raw = text(value);
  if (!raw) return "Unknown";
  if (Object.hasOwn(behaviors, raw)) return behaviors[raw as keyof typeof behaviors];
  return raw[0]!.toUpperCase() + raw.slice(1).replace(/[A-Z]/g, " $&").toLowerCase();
};

function Comparison({ label, columns, data }: { label: string; columns: string[]; data: ReactNode[][] }) {
  return (
    <div className="futures-table-wrap">
      <table aria-label={label}>
        <thead><tr>{columns.map((column) => <th scope="col" key={column}>{column}</th>)}</tr></thead>
        <tbody>{data.map(([first, ...values], index) => (
          <tr key={index}><th scope="row">{first}</th>{values.map((value, i) => <td key={i}>{value}</td>)}</tr>
        ))}</tbody>
      </table>
    </div>
  );
}

function PairReport({ report }: {report: Data}) {
  const [changed, setChanged] = useState(true);
  const pair = object(report.pair);
  const people = [object(pair.first), object(pair.second)];
  const fixture = object(report.fixture);
  const replay = object(report.decisionReplay);
  const replayPair = object(replay.pair);
  if (!pair.first || !pair.second) return <p>No comparable pair was produced. Review the replay evidence before drawing a conclusion.</p>;
  return (
    <>
      <div className="futures-line">
        <strong>{changed ? "After restart" : "Before the change"}</strong>
        <Button small onClick={() => setChanged(!changed)}>
          {changed ? "Reset default" : `Change default to ${friendly(fixture.futureDefault)}`}
        </Button>
      </div>
      <Comparison label="Two histories" columns={changed
        ? ["History", "Model result", "Keep choices", "Enforce default"]
        : ["History", "Visible", "Saved value"]}
        data={people.map((person) => {
          const name = list(person.actions).includes("chooseInitial") ? "Chose explicitly" : "Inherited";
          return changed
            ? [name, friendly(person.actual), friendly(person.explicitWins), friendly(person.currentDefaultWins)]
            : [name, friendly(person.before), friendly(object(person.persisted).resolved)];
        })} />
      {replay.reason ? <section className="futures-note">
        <strong>Replay with your rule</strong>
        <p>{text(replay.reason)}</p>
        {replayPair.first && replayPair.second ? <Comparison label="Replayed rule" columns={["History", "Result"]}
          data={[object(replayPair.first), object(replayPair.second)].map((row) =>
            [list(row.actions).includes("chooseInitial") ? "Chose explicitly" : "Inherited", friendly(row.actual)])} /> : null}
      </section> : null}
      {report.legacyAmbiguous === true && <p>Older records still contain only the saved value. The original choice cannot be recovered.</p>}
    </>
  );
}

function restoredChoice(candidate: Data, trials: Data[]) {
  const typed = trials.find((trial) => trial.worker === "localA");
  const patch = trials.find((trial) => trial.worker === "localB");
  if (!typed || !patch || trials.length !== 2 || typed.passed !== patch.passed ||
      typed.restored == null || typed.restored !== patch.restored || typed.expected !== patch.expected) return "Unknown";
  if (typed.expected != null && (typed.restored === typed.expected) !== typed.passed) return "Unknown";
  // Older reports omitted the verdict and sometimes both snapshots. An explicit
  // null means the core could not establish agreement, even if both reads match.
  const hasVerdict = Object.hasOwn(candidate, "restoredChoice");
  if (hasVerdict && candidate.restoredChoice !== typed.passed) return "Unknown";
  if (hasVerdict || typed.locked !== undefined || patch.locked !== undefined) {
    const first = object(typed.locked);
    const second = object(patch.locked);
    const keys = Object.keys(first);
    if (!text(first.resolved) || keys.length !== Object.keys(second).length ||
        keys.some((key) => first[key] !== second[key])) return "Unknown";
  }
  return typed.passed === true ? "Yes" : typed.passed === false ? "No" : "Unknown";
}

function Rehearsal({ report }: { report: Data }) {
  const candidates = rows(report.candidates);
  if (!candidates.length) return null;
  return <>
    <p>{text(report.followUp)}</p>
    <Comparison label="Storage designs" columns={["Design", "Typed replay", "Patch replay", "Restored choice"]}
      data={candidates.map((row) => {
        const trials = rows(row.trials);
        const restored = (id: string) => friendly(trials.find((trial) => trial.worker === id)?.restored);
        return row.excluded === true ? [text(row.name), "Excluded", "Excluded", "Unknown"]
          : [text(row.name), restored("localA"), restored("localB"),
            restoredChoice(row, trials)];
      })} />
    {candidates.map((candidate, index) => <details key={index}>
      <summary>{text(candidate.name)} · model patch</summary>
      <pre>{JSON.stringify(candidate.patch ?? candidate.baseline, null, 2)}</pre>
    </details>)}
  </>;
}

function Combination({ report }: { report: Data }) {
  const previews = rows(report.previews);
  const combined = object(report.patch).result;
  const example = object(report.counterexample);
  const checks = rows(report.checks);
  const requirements = rows(example.requirements);
  return <>
    {!!previews.length && <Comparison label="Model comparison" columns={["Model", "After change", "Offline"]}
      data={[...previews, ...(combined ? [object(combined)] : [])].map((row, i) =>
        [i === previews.length ? "Combined" : `Model ${i + 1}`, friendly(row.afterChange), friendly(row.whileDisconnected)])} />}
    {example.steps ? <ol>{list(example.steps).map((step, i) => <li key={i}>{text(step)}</li>)}</ol> : null}
    {(checks.length ? checks : requirements).map((row, i) =>
      <p key={i}>{friendly(row.behavior)} · {row.passed === true ? "Passed" : row.passed === false ? "Failed" : "Unknown"}</p>)}
    {example.requirements ? <Comparison label="Conflicting requirements" columns={["Requirement", "Needs", "Model 1"]}
      data={requirements.map((row) => [friendly(row.behavior), friendly(row.expected), friendly(row.actual)])} /> : null}
  </>;
}

function Stress({ report }: { report: Data }) {
  const attempts = rows(report.attempts);
  if (!attempts.length) return null;
  return <>
    <p>{text(report.assumption)}</p>
    <Comparison label="Offline restarts" columns={["Missed updates", "First restart", "Second restart", "Expected"]}
      data={attempts.map((row) => [friendly(row.offlineUpdates), friendly(list(row.observations)[0]),
        friendly(list(row.observations)[1]), friendly(row.expected)])} />
    {typeof report.firstFailure === "number" && <p>First failure after {report.firstFailure} missed {report.firstFailure === 1 ? "update" : "updates"}.</p>}
    <ol>{list(object(report.replay).steps).map((step, i) => <li key={i}>{text(step)}</li>)}</ol>
  </>;
}

const outcomeLabels: Record<string, string> = {
  decision: "The original replay found a policy choice",
  regression: "The model breaks the agreed rule",
  preserved: "The stored state retains the distinction",
  settled: "The model meets the agreed rule",
  inconclusive: "Evidence is incomplete",
};

export function Report({ record }: { record: FuturesExperiment }) {
  const report = object(record.report);
  if (!record.report) return null;
  return <>
    {record.operation.kind === "paradox" && Object.hasOwn(outcomeLabels, text(report.outcome)) &&
      <div className="futures-line">
        <strong>{outcomeLabels[text(report.outcome)]}</strong>
        {typeof report.historiesExamined === "number" && <span>{report.historiesExamined} histories examined</span>}
      </div>}
    <p className="futures-result">{text(report.reason) || "No summary available."}</p>
    {record.operation.kind === "paradox" && <PairReport report={report} />}
    {record.operation.kind === "rehearse" && <Rehearsal report={report} />}
    {record.operation.kind === "combine" && <Combination report={report} />}
    {record.operation.kind === "stress" && <Stress report={report} />}
    <details><summary>Replay evidence</summary><pre>{JSON.stringify(report, null, 2)}</pre></details>
  </>;
}

function skillReadBadge(skill: Data): { label: "Verified read" | "Partial read" | "Unobserved" | "Unavailable"; tone: "ink" | "amber" | "muted" } {
  const read = text(skill.read);
  const state = text(skill.state);
  if (read === "verified_mcp" || read === "verified_fs") return { label: "Verified read", tone: "ink" };
  // A capped MCP response delivered only part of the file: never a full verified-read badge.
  if (read === "partial_mcp") return { label: "Partial read", tone: "amber" };
  if (read === "unavailable" || state === "unavailable" || state === "explicitOnly") return { label: "Unavailable", tone: "muted" };
  return { label: "Unobserved", tone: "amber" };
}

function skillCheckBadge(skill: Data): { label: string; tone: "ink" | "danger" | "amber" } {
  const state = text(skill.satisfiedState) || text(skill.checkState);
  if (state === "verified") return { label: "Check: Verified", tone: "ink" };
  if (state === "failed") return { label: "Check: Failed", tone: "danger" };
  return { label: "Check: Unknown", tone: "amber" };
}

export function Guidance({ record }: {record: FuturesExperiment}) {
  const dna = object(record.dna);
  const skills = rows(dna.skills);
  const relevant = skills.filter((row) => !!row.check);
  const other = skills.filter((row) => !row.check);
  const selectedCount = relevant.filter((row) => row.state === "selected").length;
  const verifiedCount = relevant.filter((row) => skillReadBadge(row).label === "Verified read").length;
  const disclaimer = "Read proof reflects observed tool reads. Unobserved skills were selected without a recorded read.";
  return <details>
    <summary>
      Skills · {selectedCount} selected{verifiedCount > 0 ? ` · ${verifiedCount} verified read` : ""}
    </summary>
    <p>{dna.available === true ? `Profile · ${text(dna.profile)}.` : "Skill library unavailable."} {disclaimer}</p>
    {dna.available !== true && !relevant.length && (
      <div className="futures-tags">
        <span className="futures-tag futures-tag-muted">Unavailable</span>
        <span className="futures-tag futures-tag-amber">Check: Unknown</span>
      </div>
    )}
    {relevant.map((skill) => {
      const read = skillReadBadge(skill);
      const check = skillCheckBadge(skill);
      const revision = text(skill.revision);
      return <div className="futures-skill" key={text(skill.name)}>
        <div className="futures-line">
          <strong>{text(skill.name)}</strong>
          <div className="futures-tags">
            <span className={`futures-tag futures-tag-${read.tone}`}>{read.label}</span>
            <span className={`futures-tag futures-tag-${check.tone}`}>{check.label}</span>
          </div>
        </div>
        <div className="futures-skill-meta">
          <span>{text(skill.check)}</span>
          {read.label === "Verified read" && revision
            ? <code title={revision}>{revision.slice(0, 12)}</code>
            : read.label === "Unobserved"
              ? <small>No tool read observed</small>
              : null}
        </div>
        {skill.state !== "selected" && text(skill.reason) && <small>{text(skill.reason)}</small>}
      </div>;
    })}
    {!!other.length && <details><summary>Other skills · {other.length}</summary>
      {other.map((skill) => <p key={text(skill.name)}>{text(skill.name)} · {text(skill.reason)}</p>)}</details>}
  </details>;
}
