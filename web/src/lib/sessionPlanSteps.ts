import type { SessionPlanStep as Step } from "../generated/SessionPlanStep";

export function carryDependencies(previous: Step[], steps: Step[]) {
  const existing = new Map(previous.map((step) => [step.id, step.depends_on]));
  return steps.map((step) => {
    const retained = existing.get(step.id);
    return step.depends_on == null && retained?.length ? { ...step, depends_on: retained } : step;
  });
}

export function validDependencies(steps: Step[]) {
  if (steps.length > 100) return false;
  const index = new Map(steps.map((step) => [step.id, step]));
  const done = new Set<string>();
  const path = new Set<string>();
  function visit(step: Step): boolean {
    if (done.has(step.id)) return true;
    if (path.has(step.id)) return false;
    path.add(step.id);
    const ids = step.depends_on === undefined ? [] : step.depends_on;
    if (!Array.isArray(ids) || ids.length > 99 || new Set(ids).size !== ids.length) return false;
    for (const id of ids) {
      const required = index.get(id);
      if (!required || (step.completed && !required.completed) || !visit(required)) return false;
    }
    path.delete(step.id);
    done.add(step.id);
    return true;
  }
  return index.size === steps.length && steps.every(visit);
}

export function dependents(steps: Step[], id: string) {
  return steps.filter((step) => step.depends_on?.includes(id));
}

export function cycleCandidates(steps: Step[], id: string) {
  const blocked = new Set([id]);
  for (const current of blocked) {
    for (const step of dependents(steps, current)) blocked.add(step.id);
  }
  return blocked;
}

export function ready(steps: Step[], step: Step) {
  return !step.completed && !step.depends_on?.some((id) => !steps.find((s) => s.id === id)?.completed);
}

export function dependencyLabel(steps: Step[], step: Step) {
  if (!step.depends_on?.length) return "";
  const required = steps.filter((s) => step.depends_on?.includes(s.id));
  const pending = required.filter((s) => !s.completed);
  const titles = (pending.length ? pending : required).map((s) => s.title.trim() || "Untitled step");
  return (pending.length ? "Waiting for " : "Requires ") + titles.join(", ");
}

export const blockedHelp = "Complete the prerequisites before marking this step complete or handing it off.";
