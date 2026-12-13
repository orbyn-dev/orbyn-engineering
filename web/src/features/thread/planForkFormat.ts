import type { SessionPlan } from "../../generated/SessionPlan";
import { validPlan } from "./SessionPlanFields";

const prefix = "## Orbyn plan fork v1\n\n```json\n";
const separator = "\n```\n\n";
const origin = /^Forked from thread [\w.-]{1,256} · plan [\w.-]{1,256} · revision [1-9]\d{0,15}\n\n/;

function header(plan: SessionPlan) {
  const fields = { title: plan.title, constraints: plan.constraints, checklist: plan.steps.map((step) => step.title) };
  return prefix + JSON.stringify(fields, null, 2) + separator;
}

export function forkMarkdown(threadId: string, plan: SessionPlan, revision: number) {
  return header(plan) + `Forked from thread ${threadId} · plan ${plan.id} · revision ${revision}\n\n` + plan.markdown;
}

/** Only the exact visible header is structured. The remaining Markdown is always inert text. */
export function parseFork(text: string): SessionPlan | null {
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
    const plan = { id: "", title: fields.title, constraints: fields.constraints, markdown,
      steps: fields.checklist.map((title: string) => ({ id: "", title, completed: false })) };
    return validPlan(plan) && header(plan) + markdown === text ? plan : null;
  } catch { return null; }
}
