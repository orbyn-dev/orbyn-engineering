import { carryChecks, checkProblem, explicitCheckClears } from "../../../lib/planChecks";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanStep as Step } from "../../../generated/SessionPlanStep";
import { carryDependencies, validDependencies } from "../../../lib/sessionPlanSteps";

interface Conflict {
  key: string;
  label: string;
  draft: string;
  latest: string;
}

interface MergeResult {
  plan: SessionPlan;
  conflicts: Conflict[];
  problem: string | null;
}

function sameStep(a?: Step, b?: Step, compareNotes = true) {
  if (!a || !b) return a === b;
  if (a.title !== b.title || a.completed !== b.completed || (a.acceptance ?? "") !== (b.acceptance ?? "") ||
      (compareNotes && (a.evidence ?? "") !== (b.evidence ?? ""))) return false;
  const required = new Set(a.depends_on);
  return required.size === (b.depends_on?.length ?? 0) && !b.depends_on?.some((id) => !required.has(id));
}

// A completion made on one branch cannot certify requirements added or
// changed on the other branch, even several steps upstream.
function matchesChain(step: Step, merged: Map<string, Step>, source: Map<string, Step>) {
  const pending = new Set([step.id]);
  for (const id of pending) {
    const item = merged.get(id);
    if (!item || !sameStep(item, source.get(id), id === step.id)) return false;
    for (const required of item.depends_on ?? []) pending.add(required);
  }
  return true;
}

function describe(step: Step | undefined, steps: Step[]) {
  if (!step) return "Removed";
  const prerequisites = step.depends_on?.map((id) => {
    const index = steps.findIndex((item) => item.id === id);
    return index < 0 ? "Missing step" : `${index + 1}. ${steps[index]!.title}`;
  });
  return [step.title, step.completed ? "Completed" : "Open",
    prerequisites?.length ? "Requires " + prerequisites.join(", ") : "No prerequisites",
    ...(step.acceptance?.trim() ? ["Acceptance check · " + step.acceptance] : []),
    ...(step.evidence?.trim() ? ["Evidence note · " + step.evidence] : [])].join("\n");
}

function problemFor(plan: SessionPlan) {
  if (plan.steps.length > 100) return "The combined plan exceeds 100 steps. Remove some steps before saving.";
  if (!validDependencies(plan.steps)) {
    return "Check the combined prerequisites for missing steps, cycles or unfinished requirements.";
  }
  const bytes = new TextEncoder();
  if (!plan.title.trim() || [...plan.title].length > 200 ||
      bytes.encode(plan.markdown).length > 65536 || bytes.encode(plan.constraints).length > 2048 ||
      plan.steps.some((step) => !step.title.trim() || [...step.title].length > 300)) {
    return "Check the combined plan’s titles, Markdown and constraint limits before saving.";
  }
  return null;
}

/** A preview only. Applying it still requires a separate save against the latest revision. */
export function mergePlan(
  base: SessionPlan,
  draft: SessionPlan,
  latest: SessionPlan,
  choices: Record<string, "draft" | "latest"> = {},
): MergeResult {
  const conflicts: Conflict[] = [];
  if (!base.id.trim() || draft.id !== base.id || latest.id !== base.id) {
    return { plan: latest, conflicts, problem: "These revisions belong to different plans." };
  }
  for (const source of [base, draft, latest]) {
    if (new Set(source.steps.map((step) => step.id)).size !== source.steps.length ||
        source.steps.some((step) => !step.id.trim() || [...step.id].length > 64)) {
      return { plan: latest, conflicts, problem: "The revisions contain missing, duplicated or invalid step IDs." };
    }
  }
  const plan: SessionPlan = { ...latest, steps: [] };
  const labels = { title: "Title", markdown: "Markdown", constraints: "Constraints" };
  for (const key of ["title", "markdown", "constraints"] as const) {
    if (draft[key] === base[key] || draft[key] === latest[key]) continue;
    if (latest[key] !== base[key]) {
      conflicts.push({ key, label: labels[key], draft: draft[key], latest: latest[key] });
      if (choices[key] !== "draft") continue;
    }
    plan[key] = draft[key];
  }

  // Only the draft is a pending write. Stored revisions are complete snapshots.
  const pending = carryChecks(base.steps, carryDependencies(base.steps, draft.steps));
  const index = (steps: Step[]) => new Map(steps.map((step) => [step.id, step]));
  const original = index(base.steps);
  const local = index(pending);
  const current = index(latest.steps);
  for (const id of new Set([...current.keys(), ...local.keys()])) {
    const before = original.get(id);
    const mine = local.get(id);
    const theirs = current.get(id);
    let chosen = theirs;
    // Completion belongs to the exact requirement, including its prerequisites.
    if (!sameStep(mine, before) && !sameStep(mine, theirs)) {
      if (sameStep(theirs, before)) chosen = mine;
      else {
        const key = "step:" + id;
        conflicts.push({ key, label: "Step · " + (before ?? theirs ?? mine)!.title,
          draft: describe(mine, pending), latest: describe(theirs, latest.steps) });
        if (choices[key] === "draft") chosen = mine;
      }
    }
    if (!chosen) continue;
    // An omitted field on save would inherit the latest edges, even when the
    // user deliberately chose a version without any prerequisites.
    plan.steps.push(explicitCheckClears(!chosen.depends_on && theirs?.depends_on?.length ? { ...chosen, depends_on: [] } : chosen, theirs));
  }
  const problem = problemFor(plan);
  if (problem) return { plan, conflicts, problem };
  const merged = index(plan.steps);
  for (const step of plan.steps) {
    if (step.completed && !original.get(step.id)?.completed &&
        !matchesChain(step, merged, local) && !matchesChain(step, merged, current)) {
      return { plan, conflicts, problem: `Prerequisites changed for “${step.title}”. Reopen this step and check its requirements before marking it complete again.` };
    }
  }
  return { plan, conflicts, problem: checkProblem(plan.steps, latest.steps) };
}
