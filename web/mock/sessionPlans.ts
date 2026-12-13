import type { Thread } from "../src/api/types.ts";
import type { SessionPlanSummary } from "../src/generated/SessionPlanSummary.ts";
import type { SessionPlanState } from "../src/generated/SessionPlanState.ts";
import type { UpdateSessionPlan } from "../src/generated/UpdateSessionPlan.ts";

/** Per-scenario, immutable thread revisions served through the normal HTTP client. */
export function createSessionPlansMock() {
  const histories = new Map<string, SessionPlanState[]>();
  const invalid = { status: 400, body: { code: "invalid_input", message: "Check the plan and its steps." } };
  const conflict = { status: 409, body: { code: "session_plan_conflict", message: "Plan changed." } };
  return {
    clear: () => histories.clear(),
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
            typeof s.title !== "string" || !s.title.trim() || [...s.title].length > 300 || typeof s.completed !== "boolean") ||
          new Set(plan.steps.map((s) => s.id)).size !== plan.steps.length) return invalid;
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
