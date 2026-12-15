import type { ActivityBot, ActivityItem } from "./crewActivityModel";
import { PLAIN_STATUS } from "./crewFormat";

export interface Assignment {
  key: string;
  bot: ActivityBot;
}

export function reportedAssignments(item: ActivityItem): Assignment[] {
  const result = new Map<string, Assignment>();
  if (!item.taskId?.trim()) return [];
  for (const bot of item.bots ?? []) {
    if (!bot.id.trim() || !bot.threadId.trim() || bot.reportedTaskId !== item.taskId) continue;
    const key = JSON.stringify([item.taskId, bot.threadId, bot.id]);
    if (!result.has(key)) result.set(key, { key, bot });
  }
  return [...result.values()];
}

/** Labels are data. No Mermaid syntax, directives, links, HTML, IDs or commands from a report. */
export function caption(text: string, fallback: string) {
  return Array.from(text.replace(/[^\p{L}\p{N}\p{M} .,_-]/gu, " ").replace(/\s+/g, " ").trim()).slice(0, 60).join("") || fallback;
}

export function diagramNodes(title: string, assignments: Assignment[], edits: ReadonlyMap<string, string>) {
  return {
    task: caption(edits.get("task") ?? title, "Task"),
    bots: assignments.map(({ key, bot }, i) => ({
      label: caption(edits.get(key) ?? bot.name, `Bot ${i + 1}`),
      status: PLAIN_STATUS[bot.status].label,
    })),
  };
}

export type Nodes = ReturnType<typeof diagramNodes>;

export function diagramSource({ task, bots }: Nodes) {
  return [`flowchart LR`, `  T["${task}"]`, ...bots.map(({ label, status }, i) =>
    `  T --- B${i}["${label} · ${status}"]`)].join("\n");
}

/** Wrap at word boundaries when possible. Wide glyphs consume a full em. */
function labelLines(label: string) {
  const lines: string[] = [];
  let line = "";
  let width = 0;
  const measure = (text: string) => Array.from(text).reduce((sum, char) =>
    sum + (/^[a-ln-vx-z0-9 .,_-]$/.test(char) ? 9 : 16), 0);
  for (const word of label.split(" ")) {
    if (line && width + 9 + measure(word) > 214) {
      lines.push(line);
      line = "";
      width = 0;
    }
    for (const char of (line ? " " : "") + word) {
      const size = measure(char);
      if (width + size > 214) {
        lines.push(line);
        line = "";
        width = 0;
      }
      line += char;
      width += size;
    }
  }
  if (line) lines.push(line);
  return lines;
}

/** The themed preview and portable export share all geometry and text. */
export function diagramLayout({ task, bots }: Nodes) {
  const rows = bots.map(({ label, status }) => [...labelLines(label), status]);
  const title = labelLines(task);
  const boxHeight = (lines: string[]) => Math.max(58, lines.length * 20 + 18);
  const content = Math.max(boxHeight(title), rows.reduce((n, lines) => n + boxHeight(lines) + 18, -18));
  const height = content + 36;
  let top = 18;
  const box = (x: number, y: number, lines: string[]) => ({
    x, y, height: boxHeight(lines),
    text: lines.map((line, index) => ({ line, x: x + 120, y: y + 5 + (index - (lines.length - 1) / 2) * 20 })),
  });
  const reports = rows.map((lines) => {
    const h = boxHeight(lines);
    const y = rows.length === 1 ? height / 2 : top + h / 2;
    top += h + 18;
    return box(382, y, lines);
  });
  return {
    height, boxes: [box(18, height / 2, title), ...reports],
    paths: reports.map(({ y }) => `M258 ${height / 2} H320 V${y} H382`),
  };
}

/** Build a standalone drawing from the same data. Never copy markup, styles or links from a renderer. */
export function diagramSvg(nodes: Nodes) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const { height, boxes, paths } = diagramLayout(nodes);
  svg.setAttribute("viewBox", `0 0 640 ${height}`);
  svg.setAttribute("width", "640");
  svg.setAttribute("height", String(height));
  const shape = (name: "rect" | "path" | "text" | "title", attrs: Record<string, string | number>, content?: string) => {
    const node = document.createElementNS(ns, name);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, String(value));
    if (content) node.textContent = content;
    svg.append(node);
  };
  shape("title", {}, `Reported assignments for ${nodes.task}`);
  shape("rect", { width: 640, height, fill: "#ffffff" });
  for (const d of paths) shape("path", { d, stroke: "#64748b", fill: "none" });
  for (const box of boxes) {
    shape("rect", { x: box.x, y: box.y - box.height / 2, width: 240, height: box.height, rx: 6, stroke: "#94a3b8", fill: "#f8fafc" });
    for (const { x, y, line } of box.text) shape("text", {
      x, y, fill: "#172333", "text-anchor": "middle", "font-family": "sans-serif", "font-size": 14,
    }, line);
  }
  return new XMLSerializer().serializeToString(svg);
}
