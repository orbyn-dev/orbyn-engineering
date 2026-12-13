import { carryDependencies, validDependencies } from "../../lib/sessionPlanSteps";
import type { SessionPlan } from "../../generated/SessionPlan";
import type { SessionPlanState } from "../../generated/SessionPlanState";

export interface DraftScope {
  origin: string;
  projectId: string;
  threadId: string;
}

interface DraftFile extends DraftScope {
  format: "orbyn-session-plan-draft";
  version: 1;
  revision: number;
  plan: SessionPlan;
}

const LIMIT = 1024 * 1024;
const encoder = new TextEncoder();
const invalid = "Choose a valid Orbyn session draft JSON file.";
const different = "This draft belongs to a different session or plan.";

function fields(value: unknown, keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

function text(value: unknown): value is string {
  return typeof value === "string" && !/[\uD800-\uDFFF]/u.test(value) && !value.includes("\0");
}

function line(value: unknown, max: number): value is string {
  return text(value) && !/[\r\n]/.test(value) && [...value].length <= max;
}

/** Blank titles and unfinished checklist entries can be saved before the plan is valid. */
function validFields(value: unknown): value is SessionPlan {
  if (!fields(value, ["id", "title", "markdown", "constraints", "steps"]) ||
      !line(value.id, 256) || !line(value.title, 200) ||
      !text(value.markdown) || encoder.encode(value.markdown).length > 65536 ||
      !text(value.constraints) || encoder.encode(value.constraints).length > 2048 ||
      !Array.isArray(value.steps) || value.steps.length > 100) return false;
  const ids = new Set<string>();
  for (const step of value.steps) {
    if ((!fields(step, ["id", "title", "completed"]) && !fields(step, ["id", "title", "completed", "depends_on"])) || !line(step.id, 64) || !step.id.trim() ||
        ids.has(step.id) || !line(step.title, 300) || typeof step.completed !== "boolean") return false;
    ids.add(step.id);
  }
  return validDependencies(value.steps);
}

export function encodeDraft(scope: DraftScope, revision: number, plan: SessionPlan) {
  if (!validFields(plan)) throw new Error("Check the draft field limits before downloading.");
  const data: DraftFile = { format: "orbyn-session-plan-draft", version: 1, ...scope, revision, plan };
  const json = JSON.stringify(data, null, 2);
  if (encoder.encode(json).length > LIMIT) throw new Error("Keep the draft file within 1 MiB.");
  return json;
}

export function parseDraft(json: string, scope: DraftScope, current: SessionPlanState): DraftFile {
  if (encoder.encode(json).length > LIMIT) throw new Error("Choose a JSON draft no larger than 1 MiB.");
  let file: unknown;
  try { file = JSON.parse(json); }
  catch { throw new Error(invalid); }
  if (!fields(file, ["format", "version", "origin", "projectId", "threadId", "revision", "plan"]) ||
      file.format !== "orbyn-session-plan-draft" || file.version !== 1 ||
      typeof file.revision !== "number" || !Number.isSafeInteger(file.revision) || file.revision < 0 ||
      file.revision > 0xffffffff || !validFields(file.plan)) throw new Error(invalid);
  if (file.origin !== scope.origin || file.projectId !== scope.projectId || file.threadId !== scope.threadId ||
      file.plan.id !== (current.plan?.id ?? "") || (!current.plan && file.revision !== current.revision)) throw new Error(different);
  if (file.revision > current.revision || (current.plan && file.revision === 0)) {
    throw new Error("This draft’s revision is unavailable. Reopen Session to check the saved plan.");
  }
  if (current.plan && file.revision === current.revision) {
    file.plan.steps = carryDependencies(current.plan.steps, file.plan.steps);
    if (!validDependencies(file.plan.steps)) throw new Error(invalid);
  }
  return { format: file.format, version: file.version, ...scope, revision: file.revision, plan: file.plan };
}

export async function readDraft(file: File) {
  if (!/\.json$/i.test(file.name) || file.size > LIMIT) throw new Error("Choose a JSON draft no larger than 1 MiB.");
  const bytes = await new Promise<ArrayBuffer>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = reader.onabort = () => reject(new Error("Couldn’t read the draft file. Try again."));
    reader.onload = () => resolve(reader.result as ArrayBuffer);
    reader.readAsArrayBuffer(file);
  });
  try { return new TextDecoder("utf-8", { fatal: true }).decode(bytes); }
  catch { throw new Error("Choose a UTF-8 JSON draft."); }
}

/** On stale imports keep the saved checklist order and progress. Draft-only IDs may have been deleted. */
export function reconcileDraft(current: SessionPlanState, file: DraftFile, includeExtra: boolean) {
  if (!current.plan || file.revision === current.revision) return { plan: file.plan, extra: [] };
  const drafts = new Map(file.plan.steps.map((step) => [step.id, step]));
  const steps = current.plan.steps.map((step) => {
    const pending = drafts.get(step.id);
    drafts.delete(step.id);
    // Never carry a saved completion across a changed requirement, or re-check a reopened step.
    return pending && !step.completed ? { ...step, title: pending.title } : step;
  });
  const extra = [...drafts.values()];
  if (includeExtra) steps.push(...extra.map((step) => ({ ...step, completed: false })));
  return { plan: { ...file.plan, steps }, extra };
}
