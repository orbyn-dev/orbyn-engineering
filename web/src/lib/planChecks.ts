import type { SessionPlanStep as Step } from "../generated/SessionPlanStep";

const fields = ["acceptance", "evidence"] as const;
const encoder = new TextEncoder();
const names = { acceptance: "Acceptance check", evidence: "Evidence note" };

/** Old clients omit fields they don't understand. Only an explicit empty string clears a note. */
export function carryChecks(previous: Step[], steps: Step[]): Step[] {
  const saved = new Map(previous.map((step) => [step.id, step]));
  return steps.map((step) => {
    const prior = saved.get(step.id);
    const next = { ...step };
    for (const field of fields) {
      if (next[field] != null) continue;
      const value = prior?.[field];
      if (value != null) next[field] = value;
      else delete next[field];
    }
    return next;
  });
}

/** Restore and merge select complete snapshots, including historical absence. */
export function explicitCheckClears(step: Step, current?: Step): Step {
  const next = { ...step };
  for (const field of fields) {
    if (next[field] == null && current?.[field]) next[field] = "";
  }
  return next;
}

function affected(steps: Step[], ids: Set<string>) {
  const dependents = new Map<string, string[]>();
  for (const step of steps) for (const id of step.depends_on ?? []) {
    const children = dependents.get(id) ?? [];
    children.push(step.id);
    dependents.set(id, children);
  }
  for (const id of ids) for (const child of dependents.get(id) ?? []) ids.add(child);
  return ids;
}

/** Direct changes use the same comparison for revision review and evidence validation. */
export function requirementChanges(prior: Step, step: Step) {
  const deps = new Set(prior.depends_on);
  const title = step.title !== prior.title;
  const acceptance = (step.acceptance ?? "").trim() !== (prior.acceptance ?? "").trim();
  const prerequisites = deps.size !== (step.depends_on?.length ?? 0) || !!step.depends_on?.some((id) => !deps.has(id));
  return title || acceptance || prerequisites ? { title, acceptance, prerequisites } : null;
}

export function changedRequirements(previous: Step[], steps: Step[]): Set<string> {
  const saved = new Map(previous.map((step) => [step.id, step]));
  const changed = new Set<string>();
  for (const step of steps) {
    const prior = saved.get(step.id);
    if (prior && requirementChanges(prior, step)) changed.add(step.id);
  }
  return affected(steps, changed);
}

export function checkLimitProblem(steps: Step[]): string | null {
  for (const field of fields) {
    let total = 0;
    for (const [index, step] of steps.entries()) {
      const value = step[field] === undefined ? "" : step[field];
      if (typeof value !== "string" || value.includes("\0") || /[\uD800-\uDFFF]/u.test(value)) {
        return `Step ${index + 1} · ${names[field]} contains invalid text.`;
      }
      const size = encoder.encode(value).length;
      if (size > 2048) return `Step ${index + 1} · Keep the ${names[field].toLowerCase()} within 2 KiB.`;
      total += size;
    }
    if (total > 16384) return `${names[field]}s must fit within 16 KiB across all steps.`;
  }
  return null;
}

export const missingEvidence = "Add an evidence note before marking this step complete.";
export const staleEvidence = "Requirements changed. Reopen this step or add a fresh evidence note before saving.";

export const clearingEvidence = "Saving this step open clears the previous evidence note. It stays in revision history.";

export function reusesNote(step: Step, prior?: Step) {
  const note = step.evidence?.trim();
  return !!note && note === prior?.evidence?.trim();
}

/** Only the new revision loses the stale note. Keep the previous snapshot intact. */
export function clearStaleOpenNotes(previous: Step[], steps: Step[]) {
  const saved = new Map(previous.map((step) => [step.id, step]));
  const changed = changedRequirements(previous, steps);
  return steps.map((step) => {
    if (step.completed || !changed.has(step.id) || !reusesNote(step, saved.get(step.id))) return step;
    const next = { ...step };
    delete next.evidence;
    return next;
  });
}

export function checkWarnings(steps: Step[], previous: Step[] = []) {
  const saved = new Map(previous.map((step) => [step.id, step]));
  const changed = changedRequirements(previous, steps);
  const warnings = new Map<string, string>();
  for (const step of steps) {
    const prior = saved.get(step.id);
    const note = step.evidence?.trim();
    if (changed.has(step.id) && reusesNote(step, prior)) {
      warnings.set(step.id, step.completed ? staleEvidence : clearingEvidence);
    } else if (prior?.completed && changed.has(step.id) && !note) {
      warnings.set(step.id, staleEvidence);
    } else if (step.acceptance?.trim() && !note) warnings.set(step.id, missingEvidence);
  }
  return warnings;
}

export function checkProblem(steps: Step[], previous: Step[] = []): string | null {
  const limit = checkLimitProblem(steps);
  if (limit) return limit;
  const warnings = checkWarnings(steps, previous);
  const blocked = steps.find((step) => step.completed && warnings.has(step.id));
  return blocked ? `${blocked.title} · ${warnings.get(blocked.id)}` : null;
}

/** A linked Solo session receives requirements, never the original session's evidence. */
export function continuationSteps(steps: Step[]): Step[] {
  const reopen = affected(steps, new Set(steps.filter((step) => step.evidence?.trim()).map((step) => step.id)));
  return steps.map((step) => {
    const next = { ...step, completed: step.completed && !reopen.has(step.id) };
    delete next.evidence;
    return next;
  });
}
