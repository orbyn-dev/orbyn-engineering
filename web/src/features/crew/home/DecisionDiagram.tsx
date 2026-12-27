import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { FlowGateProvenanceRow } from "../../../generated/FlowGateProvenanceRow";
import { saveTextFile } from "../../../lib/download";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { flowApi } from "../flow/live/api";
import { decisionGroups, decisionNodes, decisionSource, decisionSvg, tieLabel } from "./decisionDiagramModel";

export interface DecisionScope {
  projectId: string;
  crew: string;
  task: string;
}

interface Props {
  scope: DecisionScope;
  title: string;
  onClose(): void;
  onAssignments?: () => void;
}

function validGate(gate: FlowGateProvenanceRow) {
  return gate && [gate.stage, gate.outcome, gate.decider, gate.rule, gate.at].every((value) => typeof value === "string")
    && [gate.lane, gate.commit].every((value) => value == null || typeof value === "string");
}

export function DecisionDiagram({ scope, title, onClose, onAssignments }: Props) {
  const read = useAsync("decision:" + JSON.stringify(scope), async (signal) => {
    const response = await flowApi.gates(scope.task, signal);
    if (response.crew !== scope.crew || response.task !== scope.task || !Array.isArray(response.gates)
      || !response.gates.every(validGate) || typeof response.truncated !== "boolean") {
      throw new Error("Unmatched gate evidence");
    }
    return { gates: response.gates, truncated: response.truncated };
  }, { fresh: true });
  const groups = useMemo(() => decisionGroups(read.data?.gates ?? []), [read.data]);
  const [edits, setEdits] = useState(new Map<number, string>());
  const [generation, setGeneration] = useState(0);
  const [failed, setFailed] = useState(false);
  const [selected, setSelected] = useState<FlowGateProvenanceRow | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  const evidence = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    if (selected) evidence.current?.focus();
    else { opener.current?.focus(); opener.current = null; }
  }, [selected]);
  // Regenerate only redraws the immutable response. A scope change remounts the entire launcher.
  const nodes = decisionNodes(groups, edits);
  return <Dialog title="Run diagram" className="run-diagram" onClose={onClose} footer={<>
    <Button onClick={onClose}>Close</Button>
    {!!nodes.length && <Button tone="primary" onClick={() => {
      setFailed(false);
      try { saveTextFile("crew-decisions.svg", decisionSvg(nodes, read.data?.truncated), "image/svg+xml;charset=utf-8"); }
      catch { setFailed(true); }
    }}>Export SVG</Button>}
  </>}>
    {onAssignments && <Button small onClick={onAssignments}>Assignments</Button>}
    <h3>Decision sequence</h3>
    <p>Workspace task · {title}</p>
    {read.status === "loading" && <p role="status">Loading decisions…</p>}
    {read.status === "error" && <>
      <p role="alert">Decision evidence unavailable for this task.</p>
      <Button small onClick={() => void read.reload()}>Retry</Button>
    </>}
    {read.data?.truncated && <p role="status">Partial history · Some decisions are missing.</p>}
    {read.status === "ready" && !nodes.length && <p>No recorded decisions.</p>}
    {!!nodes.length && <>
      <section aria-label="Decision sequence" className="run-decisions">
        {nodes.map(({ stamp, tied, rows, undated }) => {
          const totals = new Map<string, number>();
          for (const row of rows) {
            const key = `${row.label} · ${row.outcome} · ${row.actor}`;
            totals.set(key, (totals.get(key) ?? 0) + 1);
          }
          const seen = new Map<string, number>();
          return <div key={generation + stamp}
            className={undated ? "run-undated" : tied ? "run-tied" : undefined}>
            <strong>{stamp}</strong>
            {tied && <small>{tieLabel}</small>}
            {rows.map(({ index, label, outcome, actor, gate }) => {
              const summary = `${label} · ${outcome} · ${actor}`;
              const total = totals.get(summary) ?? 1;
              const occurrence = (seen.get(summary) ?? 0) + 1;
              seen.set(summary, occurrence);
              const buttonLabel = total > 1
                ? `${summary} · ${stamp} (${occurrence} of ${total})`
                : `${summary} · ${stamp}`;
              return <button key={index} type="button" aria-label={buttonLabel}
                aria-description="Show decision evidence"
                onClick={(event) => { opener.current = event.currentTarget; setSelected(gate); }}>
                <span>{label} · {outcome}</span><span>{actor}</span>
              </button>;
            })}
          </div>;
        })}
      </section>
      {selected && <section aria-label="Decision evidence" tabIndex={-1} ref={evidence} className="run-decision-proof">
        <strong>Decision evidence</strong>
        <dl>
          <dt>Stage</dt><dd>{selected.stage}</dd>
          <dt>Outcome</dt><dd>{selected.outcome}</dd>
          <dt>Decider</dt><dd>{selected.decider}</dd>
          <dt>Rule</dt><dd>{selected.rule}</dd>
          <dt>Recorded time</dt><dd>{selected.at || "Time unknown"}</dd>
          {selected.lane && <><dt>Lane</dt><dd>{selected.lane}</dd></>}
          {selected.commit && <><dt>Commit</dt><dd>{selected.commit}</dd></>}
        </dl>
        <Button small onClick={() => setSelected(null)}>Back to diagram</Button>
      </section>}
      <div className="run-diagram-actions">
        <details><summary>Edit labels</summary>
          <p>Only the stage labels change. Regenerating keeps your edits and leaves the evidence unchanged.</p>
          {nodes.flatMap(({ rows }) => rows.map(({ index, number, original }) =>
            <label key={index}>Decision {number} label
              <input value={edits.get(index) ?? original} maxLength={60}
                onChange={(event) => setEdits(new Map(edits).set(index, event.target.value))} />
            </label>))}
        </details>
        <Button small onClick={(event) => {
          opener.current = null;
          event.currentTarget.focus();
          setGeneration((n) => n + 1);
          setSelected(null);
        }}>Regenerate</Button>
      </div>
      <details><summary>Mermaid source</summary><pre>{decisionSource(nodes, read.data?.truncated)}</pre></details>
      {failed && <p role="alert">Couldn’t export the drawing. Try again or copy the Mermaid source.</p>}
    </>}
  </Dialog>;
}
