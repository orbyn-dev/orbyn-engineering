import { carryChecks, checkProblem, clearStaleOpenNotes, continuationSteps } from "../src/lib/planChecks.ts";
import { carryDependencies, ready, validDependencies } from "../src/lib/sessionPlanSteps.ts";
import type { SessionPlanAssignment } from "../src/generated/SessionPlanAssignment.ts";
import type { CrewTaskFromBrief } from "../src/generated/CrewTaskFromBrief.ts";
import type { CrewTaskFromBriefDone } from "../src/generated/CrewTaskFromBriefDone.ts";
import type { SessionPlanContinuation } from "../src/generated/SessionPlanContinuation.ts";
import type { ContinueSessionPlan } from "../src/generated/ContinueSessionPlan.ts";
import type { Thread } from "../src/api/types.ts";
import type { SessionPlanStepSearch } from "../src/generated/SessionPlanStepSearch.ts";
import type { SessionPlanStepMatch } from "../src/generated/SessionPlanStepMatch.ts";
import type { SessionPlanSummary } from "../src/generated/SessionPlanSummary.ts";
import type { SessionPlanState } from "../src/generated/SessionPlanState.ts";
import type { UpdateSessionPlan } from "../src/generated/UpdateSessionPlan.ts";

/** Per-scenario, immutable thread revisions served through the normal HTTP client. */
export function createSessionPlansMock() {
  const links: Array<{ project: string; link: SessionPlanContinuation }> = [];
  const histories = new Map<string, SessionPlanState[]>();
  const tasks = new Map<string, SessionPlanAssignment[]>();
  const key = (project: string, thread: string) => JSON.stringify([project, thread]);
  const invalid = { status: 400, body: { code: "invalid_input", message: "Check the plan and its steps." } };
  const conflict = { status: 409, body: { code: "session_plan_conflict", message: "Plan changed." } };
  return {
    clear() { histories.clear(); tasks.clear(); links.length = 0; },
    continuations(source: Thread, threads: Thread[]) {
      return links.flatMap(({ project, link }) => {
        if (project !== source.project_id || (source.id !== link.source_thread_id && source.id !== link.target_thread_id)) return [];
        const other = source.id === link.source_thread_id ? link.target_thread_id : link.source_thread_id;
        return threads.some((thread) => thread.id === other && thread.project_id === project) ? [structuredClone(link)] : [];
      });
    },
    continuePlan(source: Thread, body: unknown, threads: Thread[], create: () => Thread) {
      const request = body as Partial<ContinueSessionPlan> | null;
      if (!request || source.scratch || source.lifecycle?.parent_thread_id || source.lifecycle?.archived_at ||
          source.project_removed || source.engine === "terminal") return invalid;
      const state = histories.get(source.id)?.[0];
      if (!state?.plan || request.plan_id !== state.plan.id || request.expected_revision !== state.revision) return conflict;
      const previous = links.find(({ link }) => link.source_thread_id === source.id && link.source_revision === state.revision);
      if (previous) {
        if (previous.project !== source.project_id ||
          !threads.some((item) => item.id === previous.link.target_thread_id && item.project_id === previous.project)) return conflict;
        return { status: 200, body: structuredClone(previous.link) };
      }
      const target = create();
      const plan = { ...structuredClone(state.plan), id: `plan-${target.id}-1` };
      plan.steps = continuationSteps(plan.steps);
      histories.set(target.id, [{ revision: 1, plan }]);
      const link = { source_thread_id: source.id, source_plan_id: state.plan.id, source_revision: state.revision,
        target_thread_id: target.id, target_plan_id: plan.id, created_at: target.created_at };
      links.unshift({ project: source.project_id, link });
      return { status: 200, body: structuredClone(link) };
    },
    assign(threads: Thread[], request: CrewTaskFromBrief, answer: CrewTaskFromBriefDone) {
      const ref = request.plan_step;
      if (!ref) return null;
      const thread = threads.find((item) => item.id === ref.source_thread_id && item.project_id === request.project);
      if (!thread) return invalid;
      const current = histories.get(thread.id)?.[0];
      if (!current?.plan || current.plan.id !== ref.plan_id || current.revision !== ref.revision ||
        !current.plan.steps.some((step) => step.id === ref.step_id && ready(current.plan!.steps, step))) return conflict;
      const id = key(thread.project_id, thread.id);
      const rows = tasks.get(id) ?? [];
      if (rows.some((row) => row.active && row.plan_id === ref.plan_id && row.step_id === ref.step_id)) {
        return { status: 409, body: { code: "task_busy", message: "This plan step already has a Crew task. Stop it before reassigning." } };
      }
      const state = answer.card?.state ?? "briefed";
      const now = answer.card?.updated_at ?? null;
      rows.unshift({ task_id: answer.task_id, plan_id: ref.plan_id, revision: ref.revision, step_id: ref.step_id,
        task_state: state, stale: false, active: !["passed", "stopped", "cancelled"].includes(state),
        claimed_at: state === "running" || state === "routed" ? now : null, started_at: state === "running" ? now : null,
        accepted_at: null });
      tasks.set(id, rows);
      return null;
    },
    assignments(thread: Thread) {
      const current = histories.get(thread.id)?.[0];
      return (tasks.get(key(thread.project_id, thread.id)) ?? []).map((row) => ({
        ...row, stale: row.plan_id !== current?.plan?.id || row.revision !== current?.revision,
      }));
    },
    search(threads: Thread[], projectId: string, body: unknown) {
      const request = body as Partial<SessionPlanStepSearch> | null;
      const query = typeof request?.query === "string" ? request.query.trim() : "";
      if ([...query].length < 2 || [...query].length > 100) return invalid;
      const selected = request?.selection;
      const candidates = threads.filter((thread) => thread.project_id === projectId && (!selected || thread.id === selected.thread_id))
        .sort((a, b) => b.updated_at.localeCompare(a.updated_at));
      const matches: SessionPlanStepMatch[] = [];
      for (const thread of candidates.slice(0, 64)) {
        if (thread.scratch || thread.project_removed || thread.lifecycle?.archived_at || thread.lifecycle?.parent_thread_id ||
            thread.lifecycle?.relation === "subagent") continue;
        const state = histories.get(thread.id)?.[0];
        if (!state?.plan) continue;
        for (const step of state.plan.steps) {
          if (!step.title.toLowerCase().includes(query.toLowerCase())) continue;
          const match = { thread_id: thread.id, plan_id: state.plan.id, revision: state.revision,
            step_id: step.id, title: step.title, completed: step.completed };
          if (selected && (Object.keys(match) as (keyof SessionPlanStepMatch)[]).some((key) => selected[key] !== match[key])) continue;
          if (matches.length === 20) return { status: 200, body: { matches, partial: true } };
          matches.push(match);
        }
      }
      return { status: 200, body: { matches, partial: candidates.length > 64 } };
    },
    summaries(threads: Thread[], projectId: string): SessionPlanSummary[] {
      return threads.flatMap((thread) => {
        if (thread.project_id !== projectId || thread.scratch || thread.lifecycle?.parent_thread_id || thread.lifecycle?.archived_at) return [];
        const state = histories.get(thread.id)?.[0];
        if (!state?.plan) return [];
        const { plan, revision } = state;
        return [{ thread_id: thread.id, plan_id: plan.id, title: plan.title, revision,
          completed_steps: plan.steps.filter((s) => s.completed).length, total_steps: plan.steps.length, updated_at: thread.updated_at }];
      }).sort((a, b) => b.updated_at.localeCompare(a.updated_at));
    },
    handle(thread: string, method: string, tail: string[], body: unknown) {
      const history = histories.get(thread) ?? [];
      const current = history[0] ?? { revision: 0, plan: null };
      if (method === "GET" && tail.length === 1 && tail[0] === "history") return { status: 200, body: structuredClone(history) };
      if (tail.length) return { status: 404, body: { code: "not_found", message: "Unknown plan route." } };
      if (method === "GET") return { status: 200, body: structuredClone(current) };
      if (method !== "POST" || !body || typeof body !== "object" || !("plan" in body)) return invalid;
      const change = structuredClone(body) as UpdateSessionPlan;
      if (change.expected_revision !== current.revision) return conflict;
      const plan = change.plan;
      if (plan === null && !current.plan) return invalid;
      if (plan !== null) {
        if (!plan || plan.id !== (current.plan?.id ?? "")) return conflict;
        const bytes = (text: string) => new TextEncoder().encode(text).length;
        if (typeof plan.title !== "string" || !plan.title.trim() || [...plan.title].length > 200 ||
          typeof plan.markdown !== "string" || bytes(plan.markdown) > 65536 ||
          typeof plan.constraints !== "string" || bytes(plan.constraints) > 2048 ||
          !Array.isArray(plan.steps) || plan.steps.length > 100 ||
          plan.steps.some((s) => !s || typeof s.id !== "string" || !s.id.trim() || [...s.id].length > 64 ||
            typeof s.title !== "string" || !s.title.trim() || [...s.title].length > 300 || typeof s.completed !== "boolean" ||
            (s.acceptance != null && typeof s.acceptance !== "string") ||
            (s.evidence != null && typeof s.evidence !== "string")) ||
          new Set(plan.steps.map((s) => s.id)).size !== plan.steps.length) return invalid;
        const previous = current.plan?.steps ?? [];
        plan.steps = carryChecks(previous, carryDependencies(previous, plan.steps));
        if (!validDependencies(plan.steps) || checkProblem(plan.steps, previous)) return invalid;
        plan.steps = clearStaleOpenNotes(previous, plan.steps);
        if (!plan.id) plan.id = `plan-${thread}-${current.revision + 1}`;
      }
      const next = { revision: current.revision + 1, plan };
      histories.set(thread, [next, ...history]);
      return { status: 200, body: structuredClone(next) };
    },
  };
}

/** Seed through the same revision checks as the editor. */
export function seedInvoicePlan(api: ReturnType<typeof createSessionPlansMock>) {
  const plan = {
    id: "", title: "Improve invoice exports", markdown: "Check invoice dates and verify the exported CSV.",
    constraints: "Keep the current CSV column order.",
    steps: [
      { id: "columns", title: "Check column order", completed: false },
      { id: "dates", title: "Check invoice dates", completed: false },
    ],
  };
  const first = api.handle("t-done", "POST", [], { expected_revision: 0, plan }).body as SessionPlanState;
  api.handle("t-done", "POST", [], { expected_revision: first.revision, plan: {
    ...plan, id: first.plan!.id, steps: [
      { ...plan.steps[0]!, completed: true },
      { ...plan.steps[1]!, title: "Resolve two failed date edits" },
      { id: "verify", title: "Verify the download", completed: false },
    ],
  } });
}

/** Seed a thread's attached Chief plan for the replay fixtures (To-dos visible in the thread). */
export function seedThreadPlan(
  api: ReturnType<typeof createSessionPlansMock>,
  thread: string,
  kind: "event-log" | "interrupted",
) {
  if (kind === "interrupted") {
    api.handle(thread, "POST", [], {
      expected_revision: 0,
      plan: {
        id: "", title: "Backfill audit rows after the crash",
        markdown: "Track the interrupted backfill, its verification and the report.",
        constraints: "Keep the existing audit rows append-only.",
        steps: [
          { id: "inspect", title: "Inspect the crash and the last recorded audit row", completed: true, status: "completed" },
          { id: "backfill", title: "Backfill the missing audit rows", completed: false, status: "pending" },
          { id: "verify", title: "Verify the audit rows", completed: false, status: "pending" },
        ],
      },
    });
    return;
  }
  // Z4 replay fixture: the Chief plan moves 11 -> 11 -> 8 -> 10 entries; the latest 10 have
  // 3 complete, 1 in progress and 6 pending, kept separate from the 8 shared tasks and the
  // worker's own 8-item local checklist.
  const planBase = {
    id: "", title: "Explain how the event log resumes",
    markdown: "Track the resume trace, the boundary check and the report for this thread.",
    constraints: "Keep the existing event log and replay boundary.",
  };
  const make = (n: number, completed: number, inProgress: number, titles: string[]) => Array.from({ length: n }, (_, at) => ({
    id: "event-log-" + (at + 1),
    title: titles[at] ?? "Event-log step " + (at + 1),
    completed: at < completed,
    status: at < completed ? "completed" : at < completed + inProgress ? "in_progress" : "pending",
  }));
  const draftTitles = [
    "Read the event-log resume path", "Trace replay from the last recorded event", "Report the resume behaviour",
    "Add the replay boundary check", "Verify replay from the last event", "Review the replay boundary",
    "Document the resume limits", "Run the event-log check", "Confirm the event-log schema", "Check the replay fixtures",
    "Write the resume notes",
  ];
  const latestTitles = [
    "Read the event-log resume path", "Check the replay fixtures", "Confirm the event-log schema",
    "Trace replay from the last recorded event", "Report the resume behaviour", "Add the replay boundary check",
    "Verify replay from the last recorded event", "Review the replay boundary", "Document the resume limits",
    "Run the event-log check",
  ];
  const revisions = [
    { completed: 1, inProgress: 1, titles: draftTitles },
    { completed: 1, inProgress: 1, titles: draftTitles },
    { completed: 2, inProgress: 1, titles: latestTitles.slice(0, 8) },
    { completed: 3, inProgress: 1, titles: latestTitles },
  ];
  let planId = "";
  revisions.forEach((revision, index) => {
    const steps = make(index === 3 ? 10 : index === 2 ? 8 : 11, revision.completed, revision.inProgress, revision.titles);
    const answer = api.handle(thread, "POST", [], {
      expected_revision: index,
      plan: { ...planBase, id: planId, steps },
    });
    const state = answer.body as SessionPlanState;
    if (!planId && state.plan) planId = state.plan.id;
  });
}
