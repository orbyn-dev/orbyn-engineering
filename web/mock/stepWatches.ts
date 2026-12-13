import type { Thread } from "../src/api/types.ts";
import type { RepoRow } from "../src/generated/RepoRow.ts";
import type { StepWatch } from "../src/generated/StepWatch.ts";
import type { StepWatchCheck } from "../src/generated/StepWatchCheck.ts";
import type { SessionPlanState } from "../src/generated/SessionPlanState.ts";
import type { MockResponse } from "./api.ts";
import type { createSessionPlansMock } from "./sessionPlans.ts";

const thread = "t-done";
const project = "p-app";
const secondary: RepoRow = {
  id: "repo-7eab235f", name: "marketing-site", path: "/Users/dev/code/marketing-site", is_git: true, trusted: true,
  branch: "export-csv", branches: ["main", "export-csv"], has_remote: true, primary: false, clone: null,
};
const target = { project_id: project, thread_id: thread, repo_id: project, number: 184 };
const head = "8eac531a023ebb8f03af271a200f311ee80b7405";
const stamp = (time: string) => `2026-12-13T${time}:00Z`;
const csv = (state: string): StepWatchCheck => ({
  name: "CSV round trip", state, workflow: null, url: "https://example.com/billing/checks/184",
});
const running: StepWatchCheck[] = ["Export totals", "Invoice dates"].map((name) => ({
  name, state: "pending", workflow: null, url: null,
}));

/** Pass 613. Serve the same evidence in the originating thread, project history and Crew inbox. */
export function createStepWatchesMock() {
  let cards: StepWatch[] = [];
  let kind = "";
  let legacy = false;

  function reset(scenario: string, plans: ReturnType<typeof createSessionPlansMock>, threads: Thread[]) {
    kind = scenario.startsWith("crew-step-watch-") ? scenario.slice("crew-step-watch-".length) : "";
    cards = [];
    legacy = kind === "conflict";
    if (!kind) return;
    const verify = { id: "verify", title: "Verify CSV", completed: false,
      acceptance: "The exported CSV preserves every invoice total.", evidence: "Private note about the sample data." };
    const steps = kind === "blocked"
      ? [{ id: "export", title: "Export a sample", completed: false }, { ...verify, depends_on: ["export"] }]
      : [verify];
    let planId = "";
    for (let revision = 0; revision < (kind === "stale" ? 4 : 3); revision++) {
      const state = plans.handle(thread, "POST", [], {
        expected_revision: revision,
        plan: {
          id: planId, title: "Export invoices", constraints: "Keep column order.", markdown: "Verify the exported CSV.",
          steps,
        },
      }).body as SessionPlanState;
      planId = state.plan!.id;
      if (kind === "assigned" && state.revision === 2) {
        plans.assign(threads, {
          project, goal: "Verify CSV", brief: "Check totals.",
          plan_step: { source_thread_id: thread, plan_id: planId, revision: 2, step_id: "verify" },
        }, { task_id: "csv-verification" });
      }
    }
    if (["setup", "checks-only", "error", "conflict"].includes(kind)) return;
    const base: StepWatch = {
      ...target, id: "watch-csv", step: { source_thread_id: thread, plan_id: planId, revision: 3, step_id: "verify" },
      step_title: "Verify CSV", device: "Studio Mac", created_at: stamp("08:30"), updated_at: stamp("09:12"),
      last_checked_at: stamp("09:12"), failed_at: stamp("08:51"), recovered_at: null, active: true, needs_you: true, status: "failing", coverage: "current",
      head, checks: [csv("fail"), ...running],
    };
    const previous: StepWatch = {
      ...base, id: "watch-previous", active: false, needs_you: false, status: "superseded", coverage: "stopped",
      head: "7a3fe42a023ebb8f03af271a200f311ee80b7405", last_checked_at: stamp("08:40"), failed_at: stamp("08:40"), updated_at: stamp("08:42"), checks: [csv("fail")],
    };
    switch (kind) {
      case "secondary": cards = [{ ...base, repo_id: secondary.id }]; break;
      case "superseded": cards = [previous]; break;
      case "recovered":
      case "activity":
        cards = [{ ...base, needs_you: false, status: "passing", checks: [csv("pass")], recovered_at: stamp("09:17"), updated_at: stamp("09:17"), last_checked_at: stamp("09:17") }];
        if (kind === "activity") cards.push(previous);
        break;
      case "pending": cards = [{ ...base, needs_you: false, status: "pending", failed_at: null, checks: running }]; break;
      case "closed":
      case "stopped": cards = [{ ...base, status: kind, coverage: "stopped", active: false, needs_you: false, checks: [] }]; break;
      case "revoked":
      case "limited":
      case "paused":
      case "waiting":
        cards = [{ ...base, status: "waiting", coverage: kind, active: kind !== "revoked", needs_you: false, last_checked_at: null, failed_at: null, head: null, checks: [] }];
        break;
      case "stale":
      case "offline":
      case "degraded": cards = [{ ...base, coverage: kind, last_checked_at: stamp("08:51"), checks: [csv("fail")] }]; break;
      default: cards = [base];
    }
  }

  function handle(method: string, path: string, query: URLSearchParams, body: Record<string, unknown>): MockResponse | undefined {
    const ok = (value: unknown) => ({ status: 200, body: structuredClone(value) });
    const sameRepo = (query.get("repo_id") ?? project) === (cards[0]?.repo_id ?? project);
    if (method === "GET") {
      if (path === "/api/step-watches/needs-you") return ok(cards.filter((card) => card.needs_you));
      if (/^\/api\/projects\/[^/]+\/step-watches$/.test(path)) return ok(path === `/api/projects/${project}/step-watches` ? cards : []);
      if (/^\/api\/threads\/[^/]+\/step-watches$/.test(path)) {
        return ok(sameRepo && path === `/api/threads/${thread}/step-watches` ? cards.filter((card) => card.active) : []);
      }
    }
    if (!kind || !sameRepo || !path.startsWith(`/api/threads/${thread}/`)) return;
    if (method === "GET" && path.endsWith("/watches")) {
      return ok(legacy ? [{ thread_id: thread, repo_id: project, number: 184, created_at: stamp("08:30") }] : []);
    }
    if ((method === "GET" && path.endsWith("/pulls")) || (method === "POST" && path.endsWith("/pulls/refresh"))) {
      const checks = cards[0]?.checks ?? [];
      const failing = checks.filter((check) => check.state === "fail");
      const running = checks.filter((check) => check.state === "pending").length;
      return ok([{ number: 184, title: "Export invoices", url: "https://example.com/billing/pull/184", state: "open",
        head: "export-csv", base: "main", author: "dev", draft: false, updated_at: stamp("09:12"), labels: [],
        review_state: "none", checks_state: failing.length ? "fail" : running ? "pending" : null,
        checks: { total: checks.length, passing: checks.filter((check) => check.state === "pass").length,
          failing: failing.length, running, failing_names: failing.map((check) => check.name) } }]);
    }
    const watch = `/api/threads/${thread}/pulls/184/step-watch`;
    const card = cards[0];
    if (method === "POST" && path === watch + "/review") {
      if (card?.active && card.coverage === "current" && card.id === body.id && card.head === body.head) return ok(card);
      return { status: 409, body: { code: "watch_changed", message: "Checks changed." } };
    }
    if (method === "POST" && path === watch && kind === "error") {
      return { status: 409, body: { code: "watch_changed", message: "Couldn’t start watching." } };
    }
  }

  return { reset, handle, secondary };
}
