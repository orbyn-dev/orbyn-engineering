import type { FlowGateProvenanceRow } from "../../../generated/FlowGateProvenanceRow";
import { gateStageWord } from "../flow/live/model";
import { caption } from "./runDiagramModel";

// Canonical UTC with nine fractional digits keeps distinct service instants ordered.
// Reject calendar rollover (Date.parse accepts February 30) and timezone-free dates.
function instant(at: string) {
  const parts = /^(\d{4}-\d\d-\d\d)T([01]\d|2[0-3]):([0-5]\d):([0-5]\d)(?:\.(\d{1,9}))?(Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/.exec(at);
  if (!parts) return null;
  const [, date, hour, minute, second, fraction = "", offset] = parts;
  const day = new Date(date + "T00:00:00Z");
  if (!Number.isFinite(day.valueOf()) || day.toISOString().slice(0, 10) !== date) return null;
  const utc = new Date(date + "T" + hour + ":" + minute + ":" + second + offset).toISOString();
  return utc.slice(0, 19) + "." + fraction.padEnd(9, "0") + "Z";
}

interface Group {
  time: string | null;
  rows: { gate: FlowGateProvenanceRow; index: number }[];
}

export function decisionGroups(gates: readonly FlowGateProvenanceRow[]): Group[] {
  const groups = new Map<string | null, Group>();
  gates.forEach((gate, index) => {
    const time = instant(gate.at);
    const group: Group = groups.get(time) ?? { time, rows: [] };
    group.rows.push({ gate, index });
    groups.set(time, group);
  });
  return [...groups.values()].sort((a, b) => (a.time ?? "~") < (b.time ?? "~") ? -1 : 1);
}

export function decisionNodes(groups: Group[], edits: ReadonlyMap<number, string>) {
  let number = 0;
  return groups.map(({ time, rows }) => ({
    stamp: time ? time.replace("T", " ").replace(/\.?0+Z$/, "Z").replace("Z", " UTC") : "Time unknown",
    undated: time === null,
    tied: !!time && rows.length > 1,
    rows: rows.map(({ gate, index }) => {
      const actor = gate.decider === "code" ? "Automated" : gate.decider === "finding" ? "Finding"
        : gate.decider === "person" ? "Person" : "Unknown";
      const original = caption(gateStageWord(gate.stage), "Unknown stage");
      const label = caption(edits.get(index) ?? original, original);
      return { gate, index, number: ++number, actor, original, label, outcome: caption(gateStageWord(gate.outcome), "Unknown outcome") };
    }),
  }));
}

type Groups = ReturnType<typeof decisionNodes>;
export const tieLabel = "Same time · order unknown";

// One timestamp per cluster. No edges within a tie or to the undated cluster.
export function decisionSource(groups: Groups, partial = false) {
  const lines = ["flowchart TD"];
  if (partial) lines.push('  P["Partial history · Some decisions are missing."]');
  groups.forEach(({ stamp, tied, rows, undated }, i) => {
    lines.push('  subgraph G' + i + '["' + stamp + (tied ? " · " + tieLabel : "") + '"]');
    for (const row of rows) {
      lines.push('    D' + row.number + '["' + row.label + " · " + row.outcome + " · " + row.actor + '"]');
    }
    lines.push("  end");
    if (i && !undated && !groups[i - 1]!.undated) lines.push("  G" + (i - 1) + " --> G" + i);
  });
  return lines.join("\n");
}

export function decisionSvg(groups: Groups, partial = false) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  let y = 8;
  const line = (value: string, header = false) => {
    const node = document.createElementNS(ns, "text");
    node.setAttribute("x", header ? "16" : "36");
    node.setAttribute("y", String(y += 24));
    node.setAttribute("fill", header ? "#586476" : "#172336");
    node.textContent = value;
    svg.append(node);
  };
  if (partial) line("Partial history · Some decisions are missing.", true);
  for (const { stamp, tied, rows } of groups) {
    line(stamp + (tied ? " · " + tieLabel : ""), true);
    for (const row of rows) {
      line(row.label);
      line(row.outcome + " · " + row.actor);
    }
    y += 12;
  }
  svg.setAttribute("viewBox", "0 0 1100 " + (y + 12));
  svg.setAttribute("font-family", "sans-serif");
  svg.setAttribute("font-size", "15");
  const background = document.createElementNS(ns, "rect");
  background.setAttribute("width", "100%");
  background.setAttribute("height", "100%");
  background.setAttribute("fill", "#ffffff");
  svg.prepend(background);
  return new XMLSerializer().serializeToString(svg);
}
