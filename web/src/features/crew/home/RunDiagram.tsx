import { useState } from "react";
import { saveTextFile } from "../../../lib/download";
import { routeHref } from "../../../product/state/route";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { validTaskId } from "../writes/api";
import { DecisionDiagram, type DecisionScope } from "./DecisionDiagram";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import type { ActivityItem } from "./crewActivityModel";
import { diagramLayout, diagramNodes, diagramSource, diagramSvg, reportedAssignments, type Assignment, type Nodes } from "./runDiagramModel";
import "./runDiagram.css";

export function RunDiagramAction({ item, projectId }: { item: ActivityItem; projectId?: string }) {
  const local = useConnection((state) => state.crewPreview && !state.remote);
  const trusted = useWorkspace(({ projects }) => !!projectId && !projects.error
    && projects.data?.some((project) => project.id === projectId && project.trusted && !project.scratch && !project.library));
  const scope = local && trusted && projectId && item.flowCrewId?.trim() && item.taskId && validTaskId(item.taskId)
    ? { projectId, crew: item.flowCrewId, task: item.taskId } : null;
  return <DiagramLauncher key={JSON.stringify([item.taskId, scope])} item={item} scope={scope} />;
}

function DiagramLauncher({ item, scope }: { item: ActivityItem; scope: DecisionScope | null }) {
  const [open, setOpen] = useState(false);
  const assignments = reportedAssignments(item);
  if (!assignments.length && !scope) return null;
  return <>
    <Button small tone="quiet" onClick={() => setOpen(true)}>Diagram this run</Button>
    {open && <RunDiagram scope={scope} title={item.title} assignments={assignments} onClose={() => setOpen(false)} />}
  </>;
}

function Drawing({ nodes }: { nodes: Nodes }) {
  if (typeof SVGSVGElement === "undefined") {
    return <div className="run-drawing-fallback">
      <p role="status">Diagram preview unavailable. Showing reported assignments.</p>
      <strong>{nodes.task}</strong>
      <ul>{nodes.bots.map((bot, i) => <li key={i}>{bot.label} · {bot.status}</li>)}</ul>
    </div>;
  }
  const { height, boxes, paths } = diagramLayout(nodes);
  const reports = nodes.bots.map((bot) => `${bot.label} · ${bot.status}`).join(", ");
  return <svg role="img" aria-label={`${nodes.task}. Reported assignments: ${reports}`} viewBox={`0 0 640 ${height}`} preserveAspectRatio="xMidYMid meet">
    {paths.map((d) => <path key={d} d={d} stroke="currentColor" fill="none" />)}
    {boxes.map((box, index) => <g key={index}>
      <rect x={box.x} y={box.y - box.height / 2} width={240} height={box.height} rx={6} />
      {box.text.map(({ x, y, line }, i) =>
        <text key={i} x={x} y={y} textAnchor="middle" fill="currentColor">{line}</text>)}
    </g>)}
  </svg>;
}

function RunDiagram({ title, assignments, scope, onClose }: {
  title: string; assignments: Assignment[]; scope: DecisionScope | null; onClose(): void;
}) {
  const [decisions, setDecisions] = useState(!assignments.length);
  const [edits, setEdits] = useState(new Map<string, string>());
  const [generation, setGeneration] = useState(0);
  const [error, setError] = useState(false);
  if (scope && (decisions || !assignments.length)) {
    return <DecisionDiagram scope={scope} title={title} onClose={onClose}
      onAssignments={assignments.length ? () => setDecisions(false) : undefined} />;
  }
  const visible = assignments.slice(0, 50);
  const nodes = diagramNodes(title, visible, edits);
  const code = diagramSource(nodes);
  const label = (key: string, name: string, original: string) => <label key={key}>{name}
    <input value={edits.get(key) ?? original} maxLength={60}
      onChange={(event) => setEdits(new Map(edits).set(key, event.target.value))} />
  </label>;
  return <Dialog className="run-diagram" title="Run diagram" onClose={onClose} footer={<>
    <Button onClick={onClose}>Close</Button>
    <Button tone="primary" onClick={() => {
      setError(false);
      try { saveTextFile("crew-run.svg", diagramSvg(nodes), "image/svg+xml;charset=utf-8"); }
      catch { setError(true); }
    }}>Export SVG</Button>
  </>}>
    {scope && <Button small onClick={() => setDecisions(true)}>Decision sequence</Button>}
    <p>Lines connect a task to the bots that reported it. They show no execution order.</p>
    {assignments.length > visible.length && <p role="status">Showing and exporting the first {visible.length} of {assignments.length} reports.</p>}
    <div className="run-drawing" role="region" aria-label="Assignment diagram" tabIndex={0}>
      <Drawing key={generation} nodes={nodes} />
    </div>
    <div className="run-diagram-actions">
      <details><summary>Edit labels</summary>
        <p>Labels apply to this drawing only. Regenerating keeps your edits.</p>
        {label("task", "Task label", title)}
        {visible.map(({ key, bot }, i) => label(key, `Bot ${i + 1} label`, bot.name))}
      </details>
      <Button small onClick={() => setGeneration((n) => n + 1)}>Regenerate</Button>
    </div>
    <details><summary>Mermaid source</summary><pre>{code}</pre></details>
    <section aria-label="Relationship evidence">
      <strong>Relationship evidence</strong>
      {visible.map(({ key, bot }, i) => {
        const linkText = bot.workerThreadId ? "Open evidence" : "Open source thread";
        return <div className="run-evidence" key={key}>
          <span>{bot.name} · {nodes.bots[i]!.status}{bot.summary && <small>{bot.summary}</small>}</span>
          <a href={routeHref({ name: "thread", id: bot.workerThreadId || bot.threadId })} onClick={onClose}
            aria-label={`${linkText} for ${bot.name}, relationship ${i + 1}`}>{linkText}</a>
        </div>;
      })}
    </section>
    {error && <p role="alert">Couldn’t export the drawing. Try again or copy the Mermaid source.</p>}
  </Dialog>;
}
