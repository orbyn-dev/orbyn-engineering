/**
 * Reusable Crew workflows (W2 R17 contract v1): project-scoped plan templates.
 *
 * The wire shape is mirrored here until W2's generated `CrewWorkflow*` TS lands; the adapter
 * immediately drops prompt templates and check commands, so the UI only ever holds a safe view
 * (step label, kind, role and whether a prompt exists). Secrets and prompt text are never rendered.
 */
import { ApiFailure } from "../../../api/client";

export type WorkflowStepKind = "work" | "check" | "review" | "delivery";
export type WorkflowRole = "lead" | "builder" | "reviewer" | "designer" | "tester" | "researcher" | "architect" | "custom";

export interface WorkflowCheck {
  kind: "project" | "command";
  commands: string[];
}

/** Wire shape of one workflow step (mirror until generated TS lands). */
export interface WorkflowStepWire {
  id: string;
  label: string;
  kind: WorkflowStepKind;
  role: WorkflowRole;
  depends_on: string[];
  review: boolean;
  review_kind?: "independent";
  check?: WorkflowCheck;
  prompt_template?: string;
}

export interface WorkflowCounts { work: number; check: number; review: number; delivery: number; }

export interface WorkflowSummaryWire {
  id: string;
  project_id: string;
  name: string;
  step_count: number;
  counts: WorkflowCounts;
  steps: WorkflowStepWire[];
  created_at: string;
  updated_at: string;
}

export interface WorkflowsResponseWire {
  project_id: string;
  workflows: WorkflowSummaryWire[];
}

/** The safe step view: no prompt template and no check command text ever enters the DOM. */
export interface WorkflowStepView {
  id: string;
  label: string;
  kind: WorkflowStepKind;
  role: WorkflowRole;
  depends_on: string[];
  review: boolean;
  review_kind?: "independent";
  check_kind?: "project" | "command";
  has_prompt: boolean;
}

export interface WorkflowView {
  id: string;
  project_id: string;
  name: string;
  step_count: number;
  counts: WorkflowCounts;
  steps: WorkflowStepView[];
  created_at: string;
  updated_at: string;
  has_prompts: boolean;
}

export const WORKFLOW_LIMIT = 20;
export const WORKFLOW_NAME_MAX = 80;
export const WORKFLOW_OBJECTIVE_MAX = 200;

/** W2's exact save/plan error copy that the UI can precheck or surface. */
export const WORKFLOW_COPY = {
  nameInvalid: "Use a workflow name of 1–80 characters on one line.",
  duplicate: (name: string) => `A workflow named "${name}" already exists in this project.`,
  cap: "This project already has 20 saved workflows. Delete one before saving another.",
  secrets: "Remove secrets from workflow fields before saving.",
  notFound: "That workflow was not found in this project.",
  projectUnavailable: "This project isn't available.",
  objectiveInvalid: "Explain what this workflow should achieve in one line of up to 200 characters.",
  saveNote: "Chief saves this plan as a reusable workflow when you send the request. Nothing is saved until then.",
  useNote: "Nothing runs until you send the instruction in the Chief conversation.",
  placeholder: "Approval triage",
};

const KINDS: readonly WorkflowStepKind[] = ["work", "check", "review", "delivery"];
const ROLES: readonly WorkflowRole[] = ["lead", "builder", "reviewer", "designer", "tester", "researcher", "architect", "custom"];
const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const stringOf = (value: unknown): string => (typeof value === "string" ? value : "");
const textOf = (value: unknown): string => stringOf(value).trim();
const countOf = (value: unknown): number => (typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0);
const isKind = (value: unknown): value is WorkflowStepKind => typeof value === "string" && (KINDS as readonly string[]).includes(value);
const isRole = (value: unknown): value is WorkflowRole => typeof value === "string" && (ROLES as readonly string[]).includes(value);

function stepView(raw: unknown, index: number): WorkflowStepView | null {
  if (!isRecord(raw)) return null;
  const id = textOf(raw.id) || "step-" + (index + 1);
  const label = textOf(raw.label);
  if (!label) return null;
  const kind: WorkflowStepKind = isKind(raw.kind) ? raw.kind : "work";
  const role: WorkflowRole = isRole(raw.role) ? raw.role : "builder";
  const depends = Array.isArray(raw.depends_on) ? raw.depends_on.filter((item): item is string => typeof item === "string") : [];
  const check = isRecord(raw.check) ? raw.check : null;
  const prompt = typeof raw.prompt_template === "string" ? raw.prompt_template : null;
  return {
    id,
    label,
    kind,
    role,
    depends_on: depends,
    review: raw.review === true,
    ...(raw.review_kind === "independent" ? { review_kind: "independent" as const } : {}),
    ...(check && (check.kind === "project" || check.kind === "command") ? { check_kind: check.kind } : {}),
    has_prompt: prompt !== null && prompt.trim().length > 0,
  };
}

function countsOf(steps: readonly WorkflowStepView[], raw: unknown): WorkflowCounts {
  const fromSteps: WorkflowCounts = { work: 0, check: 0, review: 0, delivery: 0 };
  for (const step of steps) fromSteps[step.kind] += 1;
  if (!isRecord(raw)) return fromSteps;
  return {
    work: countOf(raw.work) || fromSteps.work,
    check: countOf(raw.check) || fromSteps.check,
    review: countOf(raw.review) || fromSteps.review,
    delivery: countOf(raw.delivery) || fromSteps.delivery,
  };
}

function workflowView(raw: unknown, projectId: string): WorkflowView | null {
  if (!isRecord(raw)) return null;
  const id = textOf(raw.id);
  const name = textOf(raw.name);
  if (!id || !name) return null;
  const rawSteps = Array.isArray(raw.steps) ? raw.steps : [];
  const steps = rawSteps.map(stepView).filter((step): step is WorkflowStepView => step !== null);
  return {
    id,
    project_id: textOf(raw.project_id) || projectId,
    name,
    step_count: countOf(raw.step_count) || steps.length,
    counts: countsOf(steps, raw.counts),
    steps,
    created_at: stringOf(raw.created_at),
    updated_at: stringOf(raw.updated_at),
    has_prompts: steps.some((step) => step.has_prompt),
  };
}

/** Validates the list response and returns the safe, name-sorted project workflows. */
export function readWorkflowsResponse(raw: unknown, projectId: string): { project_id: string; workflows: WorkflowView[] } {
  if (!isRecord(raw)) return { project_id: projectId, workflows: [] };
  const list = Array.isArray(raw.workflows) ? raw.workflows : [];
  const workflows = list.map((item) => workflowView(item, projectId)).filter((item): item is WorkflowView => item !== null);
  workflows.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  return { project_id: textOf(raw.project_id) || projectId, workflows };
}

export function stepKindLabel(kind: WorkflowStepKind): string {
  switch (kind) {
    case "work": return "Work";
    case "check": return "Check";
    case "review": return "Review";
    case "delivery": return "Delivery";
  }
}

export function roleLabel(role: WorkflowRole): string {
  switch (role) {
    case "lead": return "Lead";
    case "builder": return "Builder";
    case "reviewer": return "Reviewer";
    case "designer": return "Designer";
    case "tester": return "Tester";
    case "researcher": return "Researcher";
    case "architect": return "Architect";
    case "custom": return "Custom";
  }
}

/** "3 steps · 1 work · 1 check · 1 review"; zero categories are omitted. */
export function workflowCountsLine(workflow: Pick<WorkflowView, "step_count" | "counts">): string {
  const parts = [workflow.step_count + (workflow.step_count === 1 ? " step" : " steps")];
  const { work, check, review, delivery } = workflow.counts;
  if (work > 0) parts.push(work + " work");
  if (check > 0) parts.push(check + (check === 1 ? " check" : " checks"));
  if (review > 0) parts.push(review + (review === 1 ? " review" : " reviews"));
  if (delivery > 0) parts.push(delivery + (delivery === 1 ? " delivery" : " deliveries"));
  return parts.join(" · ");
}

/** "Updated 16 Dec 2026"; empty when the service gave no readable timestamp. */
export function workflowUpdatedLabel(updatedAt: string): string {
  const date = new Date(updatedAt);
  if (!updatedAt || Number.isNaN(date.getTime())) return "";
  return "Updated " + new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" }).format(date);
}

export function workflowStepMeta(step: WorkflowStepView): string {
  const parts = [stepKindLabel(step.kind), roleLabel(step.role)];
  if (step.review) parts.push(step.review_kind === "independent" ? "Independent review" : "Review");
  if (step.check_kind === "command") parts.push("Command check");
  if (step.check_kind === "project") parts.push("Project check");
  return parts.join(" · ");
}

/** Client-side precheck mirroring W2's save validation; the server/Chief remains authoritative. */
export function validateWorkflowName(name: string, existingNames: readonly string[]): { ok: true; name: string } | { ok: false; error: string } {
  const trimmed = name.trim();
  if (trimmed.length === 0 || trimmed.length > WORKFLOW_NAME_MAX || /[\r\n]/.test(trimmed)) {
    return { ok: false, error: WORKFLOW_COPY.nameInvalid };
  }
  if (existingNames.some((entry) => entry.trim().toLocaleLowerCase() === trimmed.toLocaleLowerCase())) {
    return { ok: false, error: WORKFLOW_COPY.duplicate(trimmed) };
  }
  if (existingNames.length >= WORKFLOW_LIMIT) return { ok: false, error: WORKFLOW_COPY.cap };
  return { ok: true, name: trimmed };
}

/** The person's objective is required by the UI (one line, up to 200 characters). */
export function validateWorkflowObjective(text: string): { ok: true; objective: string } | { ok: false; error: string } {
  const trimmed = text.trim();
  if (trimmed.length === 0 || trimmed.length > WORKFLOW_OBJECTIVE_MAX || /[\r\n]/.test(trimmed)) {
    return { ok: false, error: WORKFLOW_COPY.objectiveInvalid };
  }
  return { ok: true, objective: trimmed };
}

export function saveWorkflowInstruction(name: string, includePrompts: boolean): string {
  return "Save this plan as a reusable workflow named " + JSON.stringify(name.trim()) + ". Include step prompts: " + (includePrompts ? "yes" : "no") + ".";
}

export function workflowUseInstruction(workflow: Pick<WorkflowView, "name" | "id">, objective: string): string {
  return "Use the saved workflow " + JSON.stringify(workflow.name) + " (" + workflow.id + ") for this goal's plan. Objective: " + objective.trim();
}

/** Adds the instruction to the Chief composer without discarding what the person already typed. */
export function appendInstruction(existing: string, instruction: string): string {
  const base = existing.replace(/\s+$/, "");
  return base ? base + "\n\n" + instruction : instruction;
}

/** 403/404/other honest copy for a failed list read. */
export function listFailureCopy(failure: ApiFailure): { title: string; body: string; kind: "forbidden" | "missing" | "error" } {
  if (failure.status === 403) {
    return { kind: "forbidden", title: "You can't view workflows in this project", body: failure.message || "Ask a project owner for access." };
  }
  if (failure.status === 404) {
    return { kind: "missing", title: WORKFLOW_COPY.projectUnavailable, body: failure.message || "Workflows could not be loaded for this project." };
  }
  return { kind: "error", title: "Couldn't load workflows", body: failure.message || "The Orbyn service didn't answer." };
}

/** Server 404/403 copy for a failed delete; 404 becomes W2's preferred not-found wording. */
export function deleteFailureCopy(failure: ApiFailure): ApiFailure {
  if (failure.status === 404) return new ApiFailure("workflow_not_found", WORKFLOW_COPY.notFound, 404);
  return failure;
}
