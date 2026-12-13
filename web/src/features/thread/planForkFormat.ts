import type { SessionPlan } from "../../generated/SessionPlan";
import { validPlan } from "./SessionPlanFields";

const legacy = "## Orbyn plan fork v1\n\n```json\n";
const linked = legacy.replace("v1", "v2");
const separator = "\n```\n\n";
const origin = /^Forked from thread [\w.-]{1,256} · plan [\w.-]{1,256} · revision [1-9]\d{0,15}\n\n/;

function header(plan: SessionPlan) {
  const fields = { title: plan.title, constraints: plan.constraints, checklist: plan.steps.map((step) => step.title) };
  if (!plan.steps.some((step) => step.depends_on?.length)) return legacy + JSON.stringify(fields, null, 2) + separator;
  // Visible one-based positions are portable. No source step identity travels with the fork.
  const positions = new Map(plan.steps.map((step, i) => [step.id, i + 1]));
  const prerequisites = plan.steps.map((step) => (step.depends_on ?? []).map((id) => positions.get(id)));
  return linked + JSON.stringify({ ...fields, prerequisites }, null, 2) + separator;
}

export function forkMarkdown(threadId: string, plan: SessionPlan, revision: number) {
  return header(plan) + `Forked from thread ${threadId} · plan ${plan.id} · revision ${revision}\n\n` + plan.markdown;
}

/** Only the exact visible header is structured. The remaining Markdown is always inert text. */
export function parseFork(text: string): SessionPlan | null {
  const prefix = text.startsWith(linked) ? linked : legacy;
  if (!text.startsWith(prefix) || new TextEncoder().encode(text).length > 65536 || text.includes("\0")) return null;
  const end = text.indexOf(separator, prefix.length);
  if (end < 0) return null;
  const markdown = text.slice(end + separator.length);
  if (!origin.test(markdown)) return null;
  try {
    const fields: unknown = JSON.parse(text.slice(prefix.length, end));
    if (!fields || typeof fields !== "object" || !("title" in fields) || typeof fields.title !== "string"
      || !("constraints" in fields) || typeof fields.constraints !== "string"
      || !("checklist" in fields) || !Array.isArray(fields.checklist) || fields.checklist.length > 100
      || fields.checklist.some((title) => typeof title !== "string" || /[\r\n\0]/.test(title))
      || /[\r\n\0]/.test(fields.title) || fields.constraints.includes("\0")) return null;
    const rows = "prerequisites" in fields ? fields.prerequisites : [];
    const count = fields.checklist.length;
    if (!Array.isArray(rows) || rows.length !== (prefix === linked ? count : 0) ||
      rows.some((row) => !Array.isArray(row) || row.length > 99 ||
        row.some((n) => !Number.isInteger(n) || n < 1 || n > count))) return null;
    const plan = { id: "", title: fields.title, constraints: fields.constraints, markdown,
      steps: fields.checklist.map((title: string, i) => ({ id: String(i + 1), title, completed: false,
        ...(rows[i]?.length ? { depends_on: rows[i].map(String) } : {}) })) };
    return validPlan(plan) && header(plan) + markdown === text ? plan : null;
  } catch { return null; }
}

export function freshForkSteps(steps: SessionPlan["steps"]) {
  const ids = new Map(steps.map((step) => [step.id, crypto.randomUUID()]));
  return steps.map((step) => ({ ...step, id: ids.get(step.id)!,
    ...(step.depends_on ? { depends_on: step.depends_on.map((id) => ids.get(id)!) } : {}) }));
}
