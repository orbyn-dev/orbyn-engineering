import type { SessionPlan } from "../../../generated/SessionPlan";

// Structured labels are plain text, even when someone pasted Markdown into them.
const label = (value: string) => value.replace(/[\r\n]+/g, " ").replace(/([\\`*_<>[\]~&])/g, "\\$1");

/** A human-readable snapshot. No session, assignment or internal step IDs. */
export function sessionPlanMarkdown(plan: SessionPlan, revision: number): string {
  const heading = `# ${label(plan.title)}`;
  const parts = [heading, `Revision ${revision}`];
  if (plan.constraints) {
    parts.push("## Constraints", plan.constraints.split(/\r\n?|\n/).map((line) => "    " + line).join("\n"));
  }
  if (plan.steps.length) {
    parts.push("## Checklist", plan.steps.map((step) =>
      `- [${step.completed ? "x" : " "}] ${label(step.title)}` +
      (step.acceptance ? "\n  - Acceptance check: " + label(step.acceptance) : "") +
      (step.depends_on?.length ? "\n  - Prerequisites: " + step.depends_on.map((id) =>
        "step " + (plan.steps.findIndex((s) => s.id === id) + 1)).join(", ") : "")).join("\n"));
  }
  if (plan.markdown) {
    const body = plan.markdown.replace(/^#[ \t]+([^\r\n]+)(?:\r?\n|$)/, (all, title: string) =>
      title.trim() === plan.title.trim() ? "" : all);
    if (body.trim()) parts.push("## Plan", body);
  }
  return parts.join("\n\n") + "\n";
}
