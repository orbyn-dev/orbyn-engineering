/**
 * The mock's Flow reads (`/api/crew/flow/*`): the crews that have work, a crew's tasks with the ten cells of each, one task
 * zoomed, one task's Run page read, the task that made one pull request and one task's checks, artifacts and diff. They
 * answer in the Crew scenarios (`crew`, `crew-<state>`) and nowhere else, so the default scenario keeps every Crew route at
 * 404 as the service does with Crew Preview off. A sample with a `run` answers the Run page route; one without it keeps the
 * older service's 404, so the page falls back to its Flow-based Planned marks. The run link answers the sample task whose
 * run published the first project's #142, so the pull request page's Run tab is drawn in the mock and no other pull request
 * links. A sample with an `artifacts` answers the artifacts route; one without it keeps the older service's 404 too. The
 * sample tasks exercise every state the real data can have: running, needs
 * you, failed after loops, merged and waiting for review, skipped stages, queued and stopped, and gates decided by
 * the code, by a person and by a confirmed finding, with a reviewer lane and reasons once the task is over. Reads only.
 *
 * The person's two writes (`POST /api/crew/tasks/{id}/cancel` and `/rerun-checks`) are answered by `board.ts`, for the zoom as well.
 *
 * Scenarios: `crew` (two crews), `crew-empty` (no crews), `crew-flow-empty` (a crew with no tasks), `crew-flow-truncated`
 * (the service's cap was hit), `crew-flow-many` (more tasks than one page), `crew-flow-hostile` (extra fields on lanes and findings that no screen may draw), `crew-flow-leak` (a service that wrongly sends a gate reason
 * for a task that is not over, which the screen must not show).
 */
import type { FlowCell } from "../src/generated/FlowCell.ts";
import type { FlowCellState } from "../src/generated/FlowCellState.ts";
import type { FlowCrewList } from "../src/generated/FlowCrewList.ts";
import type { FlowCounts } from "../src/generated/FlowCounts.ts";
import type { FlowFilter } from "../src/generated/FlowFilter.ts";
import type { FlowFinding } from "../src/generated/FlowFinding.ts";
import type { FlowFindingDismissal } from "../src/generated/FlowFindingDismissal.ts";
import type { FlowLaneDetail } from "../src/generated/FlowLaneDetail.ts";
import type { FlowLaneRule } from "../src/generated/FlowLaneRule.ts";
import type { FlowRoute } from "../src/generated/FlowRoute.ts";
import type { FlowRunLink } from "../src/generated/FlowRunLink.ts";
import type { FlowRunPage } from "../src/generated/FlowRunPage.ts";
import type { FlowRunVerifyResult } from "../src/generated/FlowRunVerifyResult.ts";
import type { FlowStage } from "../src/generated/FlowStage.ts";
import type { FlowTaskArtifacts } from "../src/generated/FlowTaskArtifacts.ts";
import type { FlowTaskArtifactDiff } from "../src/generated/FlowTaskArtifactDiff.ts";
import type { FlowTaskDetail } from "../src/generated/FlowTaskDetail.ts";
import type { FlowTaskGates } from "../src/generated/FlowTaskGates.ts";
import type { FlowTaskList } from "../src/generated/FlowTaskList.ts";
import type { FlowTaskRow } from "../src/generated/FlowTaskRow.ts";
import type { MockResponse } from "./api.ts";
import { HOSTILE } from "./hostile.ts";

export const MOCK_CREW = "crew-redirect-0001";
export const MOCK_CREW_TWO = "crew-docs-0002";
/** The project whose pull request the one sample with a run link published. */
export const MOCK_LINK_PROJECT = "p-app";

const STAGES: FlowStage[] = ["brief", "route", "build", "checks", "code", "security", "finding", "merge", "main", "you"];

/** A line of ten cells: every stage is `pending` unless the list says otherwise. */
function line(states: Partial<Record<FlowStage, FlowCellState | [FlowCellState, Partial<FlowCell>]>>): FlowCell[] {
  return STAGES.map((stage) => {
    const given = states[stage];
    const [state, extra] = Array.isArray(given) ? given : [given ?? "pending", {}];
    return { stage, state, ...extra };
  });
}

interface Sample {
  row: FlowTaskRow;
  detail: Omit<FlowTaskDetail, "row" | "truncated" | "crew">;
  /** The Run page read answers for this task. A sample without one keeps the older service's 404. */
  run?: FlowRunPage;
  /** The checks, artifacts and diff read answers for this task. A sample without one keeps the older service's 404. */
  artifacts?: FlowTaskArtifacts;
  /** The pinned read-only unified diff read. A sample without one keeps the older service's 404. */
  artifactDiff?: FlowTaskArtifactDiff;
  /** The read-only gate provenance read. */
  gates?: FlowTaskGates;
}

const RUN_COMMIT = "a41c9e2c0ffee0123456789abcdef0123456789a";
const BASE_COMMIT = "0b1e5f00c0ffee0123456789abcdef0123456789b";

const SAMPLE_PATCH_FILES: FlowTaskArtifactDiff["files"] = [
  {
    path: "auth/redirect.ts",
    status: "modified",
    added: 2,
    removed: 1,
    binary: false,
    patch: [
      "diff --git a/auth/redirect.ts b/auth/redirect.ts",
      "--- a/auth/redirect.ts",
      "+++ b/auth/redirect.ts",
      "@@ -10,3 +10,4 @@ export function safeNext(next: string | null) {",
      "-  return next ?? \"/\";",
      "+  if (!next || !next.startsWith(\"/\") || next.startsWith(\"//\")) return \"/\";",
      "+  return next;",
      " }",
    ].join("\n"),
  },
  {
    path: "auth/redirect.test.ts",
    status: "modified",
    added: 1,
    removed: 0,
    binary: false,
    patch: [
      "diff --git a/auth/redirect.test.ts b/auth/redirect.test.ts",
      "--- a/auth/redirect.test.ts",
      "+++ b/auth/redirect.test.ts",
      "@@ -5,2 +5,3 @@ describe(\"safeNext\", () => {",
      "   expect(safeNext(\"/home\")).toBe(\"/home\");",
      "+  expect(safeNext(\"//evil.com\")).toBe(\"/\");",
      " });",
    ].join("\n"),
  },
];

/** The change the checks read in the samples: two files, +18 −4, as the frame draws it. */
const SAMPLE_DIFF: FlowTaskArtifacts["diff"] = {
  base: BASE_COMMIT,
  files: [
    { path: "auth/redirect.ts", status: "modified", added: 12, removed: 3 },
    { path: "auth/redirect.test.ts", status: "modified", added: 6, removed: 1 },
  ],
  files_total: 2,
  added: 18,
  removed: 4,
  truncated: false,
};

const row = (id: string, name: string, kind: string, engine: string | null, state: string, round: number, cells: FlowCell[], at: string): FlowTaskRow => ({
  id,
  name,
  kind,
  engine,
  owner: "Lead",
  state,
  could_not_start: false,
  resumed: false,
  round,
  cells,
  created_at: `2026-11-07T${at}:00Z`,
  updated_at: `2026-11-07T${at}:30Z`,
});

const brief = { purpose: "Use next when it points inside the app", files: ["auth/redirect.ts", "auth/redirect.test.ts"], budget_turns: 40, budget_minutes: 30 };

function invoiceAssignment(): Sample {
  const id = "task-invoice";
  return {
    row: row(id, "Check invoice dates", "implement", "claude", "failed", 1,
      line({ brief: "done", route: "done", build: "done", checks: ["failed", { passed: 1, of: 2 }] }), "13:31"),
    detail: {
      brief: { ...brief, purpose: "Verify invoice dates against the CSV fixture", files: ["invoices.csv"] },
      route: { engine: "claude", model: "Sonnet 5.5", tier: "builder" },
      lanes: [], findings: [], gates: [], rounds: [{ n: 1, task: id, state: "failed" }],
      merge: null, watch: null, you: null,
    },
  };
}

/** The service can return a partial order. Do not infer chronology from the array position. */
function invoiceDecisions(): Sample {
  const sample = invoiceAssignment();
  sample.row.created_at = "2026-11-07T13:20:00Z";
  sample.detail.gates = [
    { stage: "review", decision: "pass", decided_by: "code", lane: "Docs", at: "2026-11-07T13:29:00Z" },
    { stage: "checks", decision: "fail", decided_by: "person", at: "" },
    { stage: "checks", decision: "pass", decided_by: "code", at: "2026-11-07T13:25:00Z" },
    { stage: "review", decision: "fail", decided_by: "confirmed_finding", lane: "Correctness", at: "2026-11-07T13:29:00Z" },
  ];
  return sample;
}

function samples(): Sample[] {
  return [
    {
      row: row("task-redirect", "Use next in the auth redirect", "implement", "claude", "verifying", 1, line({ brief: "done", route: "done", build: "done", checks: ["running", { passed: 2, of: 3 }], code: ["running", { lanes: 3 }], security: ["running", { lanes: 1 }] }), "14:02"),
      detail: {
        brief,
        route: {
          engine: "claude",
          model: "Sonnet 5.5",
          tier: "builder",
          rejected: [{ engine: "opencode", why: "not_signed_in", reason: "Not signed in on this device." }],
        },
        lanes: [
          { lane: "Correctness", group: "code", task: "task-redirect-r1", round: 1, state: "passed", engine: "codex", model: "GPT-5.5", findings: 0, confirmed: 0, unconfirmed: 0, tier: "lead", commit: "a41c9e2c0ffee0123456789abcdef0123456789a", same_engine: false },
          { lane: "Performance", group: "code", task: "task-redirect-r2", round: 1, state: "running", engine: "opencode", model: "DeepSeek V4", findings: 0, confirmed: 0, unconfirmed: 0 },
          { lane: "Docs", group: "code", task: "task-redirect-r3", round: 1, state: "passed", engine: "opencode", model: "DeepSeek V4", findings: 1, confirmed: 0, unconfirmed: 1, same_engine: true },
          { lane: "security", group: "security", task: "task-redirect-r4", round: 1, state: "running", engine: "codex", model: "GPT-5.5", findings: 0, confirmed: 0, unconfirmed: 0 },
        ],
        findings: [{ id: "f-1", lane: "Docs", round: 1, severity: "low", path: "docs/login.md", line: 12, claim: "The example uses //evil.com", evidence: "12  next: \"//evil.com\" // a browser reads this as another site", check: "unconfirmed", status: "open", blocks: false, fix_task: null, commit: RUN_COMMIT }],
        gates: [{ stage: "checks", decision: "pass", decided_by: "code", lane: null, reason: null, at: "2026-11-07T14:10:00Z" }],
        rounds: [{ n: 1, task: "task-redirect", state: "verifying" }],
        merge: null,
        watch: null,
        you: null,
      },
      // Not final: the service withholds a check's command and proves line, so the page must say so.
      run: {
        task: "task-redirect", crew: MOCK_CREW, state: "verifying", finished: false,
        prompt: { text: "Use next when it points inside the app.", hidden: true, truncated: false },
        checks: [
          { label: "", outcome: "pass", exit_code: 0, duration_ms: 4000, proves: "", commit: RUN_COMMIT },
          { label: "", outcome: "fail", exit_code: 1, duration_ms: 22000, proves: "", commit: RUN_COMMIT },
        ],
        not_verified: [], commit: RUN_COMMIT, pull: null, added_checks: [], truncated: false,
      },
      // The build under way: two checks, none of them naming an artifact yet, and the change they read.
      artifacts: {
        task: "task-redirect", crew: MOCK_CREW,
        checks: [
          { id: "check-1", kind: "test", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: RUN_COMMIT, artifacts: [] },
          { id: "check-2", kind: "lint", task: "task-redirect", outcome: "fail", exit_code: 1, duration_ms: 22000, commit: RUN_COMMIT, artifacts: [] },
        ],
        diff: SAMPLE_DIFF, diff_absent: null, head: RUN_COMMIT, head_absent: null, finished: false, truncated: false,
      },
      artifactDiff: {
        crew: MOCK_CREW, task: "task-redirect", base: BASE_COMMIT, checked_commit: RUN_COMMIT, head: RUN_COMMIT,
        head_absent: null, diff_absent: null, author: "worker-01", branch: "crew/redirect-fix", lease: ["auth/**"],
        files_total: 2, added: 3, removed: 1, files: SAMPLE_PATCH_FILES, truncated: false,
      },
      gates: {
        crew: MOCK_CREW, task: "task-redirect", finished: false, truncated: false,
        gates: [{ stage: "checks", rule: "Checks", decider: "code", outcome: "pass", commit: RUN_COMMIT, lane: null, reason: null, at: "2026-11-07T14:10:00Z" }],
      },
    },
    {
      row: row("task-needs", "Project icon picker", "implement", "codex", "needs_person", 1, line({ brief: "done", route: "done", build: "needs_you" }), "13:40"),
      detail: { brief: { ...brief, purpose: "Let a person pick a project icon" }, route: { engine: "codex", model: "Terra", tier: "builder" }, lanes: [], findings: [], gates: [], rounds: [{ n: 1, task: "task-needs", state: "needs_person" }], merge: null, watch: null, you: { review_state: "waiting", due_unix: null, needs_person: "The worker asked which icon set to use." } },
    },
    {
      row: row("task-failed", "Rename the legacy returnTo helper", "implement", "claude", "failed", 3, line({ brief: "done", route: "done", build: "failed", checks: ["failed", { passed: 2, of: 3 }] }), "13:10"),
      detail: { brief, route: { engine: "claude", model: "Sonnet 5.5", tier: "builder" }, lanes: [], findings: [], gates: [{ stage: "checks", decision: "fail", decided_by: "code", lane: null, reason: null, at: "2026-11-07T13:20:00Z" }], rounds: [{ n: 1, task: "task-failed", state: "failed" }, { n: 2, task: "task-failed-fix1", state: "failed" }, { n: 3, task: "task-failed-fix2", state: "failed" }], merge: null, watch: null, you: null },
      // Final: the service now carries each check's command and proves line.
      run: {
        task: "task-failed", crew: MOCK_CREW, state: "failed", finished: true,
        prompt: { text: "Rename the helper without changing its callers.", hidden: false, truncated: false },
        checks: [
          { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 4000, proves: "The changed files follow the style rules.", commit: RUN_COMMIT },
          { label: "pnpm test auth", outcome: "fail", exit_code: 1, duration_ms: 22000, proves: "The old name still resolves.", commit: RUN_COMMIT },
          { label: "pnpm test:types", outcome: "skipped", exit_code: null, duration_ms: 0, proves: "Every caller uses the new name.", commit: RUN_COMMIT },
        ],
        not_verified: ["The mobile app's callers: no check covers them."], commit: RUN_COMMIT, pull: null, added_checks: [], truncated: false,
      },
      // Three rows, one of them a lead's repro check the task's key does not name. No check producer stores an artifact yet,
      // so no row names one.
      artifacts: {
        task: "task-failed", crew: MOCK_CREW,
        checks: [
          { id: "check-1", kind: "test", task: "task-failed", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: RUN_COMMIT, artifacts: [] },
          { id: "check-2", kind: "test", task: "task-failed", outcome: "fail", exit_code: 1, duration_ms: 22000, commit: RUN_COMMIT, artifacts: [] },
          { id: "lead-repro-1", task: "task-failed", outcome: "fail", exit_code: 1, duration_ms: 1000, commit: RUN_COMMIT, artifacts: [] },
        ],
        diff: SAMPLE_DIFF, diff_absent: null, head: RUN_COMMIT, head_absent: null, finished: false, truncated: false,
      },
    },
    {
      row: row("task-merged", "Update the login docs", "docs", "codex", "passed", 1, line({ brief: "done", route: "done", build: "done", checks: ["done", { passed: 2, of: 2 }], code: ["done", { lanes: 2 }], security: "skipped", finding: "done", merge: "done", main: "done", you: "review_waiting" }), "12:30"),
      detail: {
        brief: { ...brief, purpose: "Say how the redirect works", files: ["docs/login.md"] },
        route: { engine: "codex", model: "Terra", tier: "builder" },
        lanes: [{ lane: "Docs", group: "code", task: "task-merged-r1", round: 1, state: "passed", engine: "codex", model: "GPT-5.5", findings: 0, confirmed: 0, unconfirmed: 0 }],
        findings: [],
        gates: [
          { stage: "checks", decision: "pass", decided_by: "code", lane: null, reason: "2 of 2 checks ran on the commit and passed", at: "2026-11-07T12:40:00Z" },
          { stage: "checks", decision: "pass", decided_by: "person", lane: null, reason: "A person checked this, and it holds.", at: "2026-11-07T12:42:00Z" },
          { stage: "review", decision: "pass", decided_by: "code", lane: "Docs", reason: "The latest read-only run completed at this commit and no unresolved finding holds the lane.", at: "2026-11-07T12:45:00Z" },
          { stage: "merge", decision: "pass", decided_by: "code", lane: null, reason: "Merged by Crew <b>docs</b>", at: "2026-11-07T12:50:00Z" },
        ],
        rounds: [{ n: 1, task: "task-merged", state: "passed" }],
        merge: { state: "merged", risk: "low", reasons: ["docs only"], mode: "full" },
        watch: "green",
        you: { review_state: "waiting", due_unix: Date.parse("2026-11-08T12:50:00Z") / 1000, needs_person: null },
      },
      // Final, with the forge's number and what the run published.
      run: {
        task: "task-merged", crew: MOCK_CREW, state: "passed", finished: true,
        prompt: { text: "Say how the redirect works.", hidden: false, truncated: false },
        checks: [
          { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 4000, proves: "The changed files follow the style rules.", commit: RUN_COMMIT },
          { label: "pnpm test docs", outcome: "pass", exit_code: 0, duration_ms: 22000, proves: "The example shows the redirect.", commit: RUN_COMMIT },
        ],
        not_verified: ["The mobile app's redirect: no check covers it."], commit: RUN_COMMIT,
        pull: { number: 142, branch: "crew/login-docs", commit: RUN_COMMIT }, added_checks: [], truncated: false,
      },
      // A passed task whose checkout is gone: the checks are there and the read names why there is no diff. No check
      // producer stores an artifact yet, so no row names one.
      artifacts: {
        task: "task-merged", crew: MOCK_CREW,
        checks: [
          { id: "check-1", kind: "lint", task: "task-merged", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: RUN_COMMIT, label: "pnpm lint", proves: "The changed files follow the style rules.", artifacts: [] },
          { id: "check-2", kind: "test", task: "task-merged", outcome: "pass", exit_code: 0, duration_ms: 22000, commit: RUN_COMMIT, label: "pnpm test docs", proves: "The example shows the redirect.", artifacts: [] },
        ],
        diff: null, diff_absent: "no_checkout", head: null, head_absent: "no_checkout", finished: true, truncated: false,
      },
      artifactDiff: {
        crew: MOCK_CREW, task: "task-merged", base: BASE_COMMIT, checked_commit: RUN_COMMIT, head: null,
        head_absent: "no_checkout", diff_absent: "no_checkout", author: "worker-02", branch: "crew/login-docs", lease: ["docs/login.md"],
        files_total: 0, added: 0, removed: 0, files: [], truncated: false,
      },
      gates: {
        crew: MOCK_CREW, task: "task-merged", finished: true, truncated: false,
        gates: [
          { stage: "checks", rule: "Checks", decider: "code", outcome: "pass", commit: RUN_COMMIT, lane: null, reason: "2 of 2 checks ran on the commit and passed", at: "2026-11-07T12:40:00Z" },
          { stage: "checks", rule: "Checks", decider: "person", outcome: "pass", commit: null, lane: null, reason: "A person checked this, and it holds.", at: "2026-11-07T12:42:00Z" },
          { stage: "review", rule: "Review · Docs (repo rule)", decider: "code", outcome: "pass", commit: RUN_COMMIT, lane: "Docs", reason: "The latest read-only run completed at this commit and no unresolved finding holds the lane.", at: "2026-11-07T12:45:00Z" },
          { stage: "merge", rule: "Merge queue", decider: "code", outcome: "pass", commit: RUN_COMMIT, lane: null, reason: "Merged by Crew <b>docs</b>", at: "2026-11-07T12:50:00Z" },
        ],
      },
    },
    {
      row: row("task-queued", "Move the CHANGELOG entry", "docs", null, "briefed", 1, line({ brief: "done" }), "12:00"),
      detail: { brief: { ...brief, purpose: "Move the entry", files: ["CHANGELOG.md"] }, route: null, lanes: [], findings: [], gates: [], rounds: [{ n: 1, task: "task-queued", state: "briefed" }], merge: null, watch: null, you: null },
    },
    {
      row: row("task-stopped", "Add a rate limit to the login route", "implement", "codex", "stopped", 2, line({ brief: "done", route: "done", build: "done", checks: ["done", { passed: 5, of: 5 }], code: ["done", { lanes: 3 }], security: ["failed", { lanes: 2 }], finding: "failed" }), "11:20"),
      detail: {
        brief: { ...brief, purpose: "Add a rate limit", files: ["auth/login.ts"] },
        route: { engine: "codex", model: "Sol", tier: "lead" },
        lanes: [{ lane: "security", group: "security", task: "task-stopped-r1", round: 2, state: "passed", engine: "claude", model: "Opus 5.5", findings: 2, confirmed: 2, unconfirmed: 0 }],
        findings: [{ id: "f-2", lane: "security", round: 2, severity: "high", path: "auth/login.ts", line: 41, claim: "The limit resets on every request", evidence: "41  limit = attempts.length; // rebuilt from this request alone", check: "confirmed", status: "open", blocks: true, fix_task: "task-stopped-fix", commit: RUN_COMMIT }],
        gates: [{ stage: "finding_check", decision: "confirmed", decided_by: "confirmed_finding", lane: null, reason: "A confirmed finding still blocks", at: "2026-11-07T11:50:00Z" }],
        rounds: [{ n: 1, task: "task-stopped", state: "failed" }, { n: 2, task: "task-stopped-fix", state: "stopped" }],
        merge: null,
        watch: null,
        you: null,
      },
      // The read answers and is empty: no check ran, and the checkout could not be read.
      artifacts: {
        task: "task-stopped", crew: MOCK_CREW,
        checks: [], diff: null, diff_absent: "unreadable", finished: true, truncated: false,
      },
    },
  ];
}

/** Sixty plain rows for the paging state. */
function many(): Sample[] {
  return Array.from({ length: 60 }, (_, at) => ({
    row: row(`task-m${at}`, `Sample task ${at + 1}`, "implement", at % 2 === 0 ? "claude" : "codex", "passed", 1, line({ brief: "done", route: "done", build: "done", checks: ["done", { passed: 3, of: 3 }] }), "10:00"),
    detail: { brief, route: null, lanes: [], findings: [], gates: [], rounds: [{ n: 1, task: `task-m${at}`, state: "passed" }], merge: null, watch: null, you: null },
  }));
}

const has = (cells: FlowCell[], pred: (cell: FlowCell) => boolean) => cells.some(pred);
const inFilter = (task: FlowTaskRow, filter: FlowFilter): boolean => {
  switch (filter) {
    case "all": return true;
    case "needs_you": return has(task.cells, (c) => c.state === "needs_you");
    case "reviewing": return has(task.cells, (c) => (c.stage === "code" || c.stage === "security") && c.state === "running");
    case "failed": return has(task.cells, (c) => c.state === "failed");
    case "passed": return task.state === "passed";
  }
};

const missing = (what: string): MockResponse => ({ status: 404, body: { code: "not_found", message: `${what} not found` } });
const invalid = (message: string): MockResponse => ({ status: 422, body: { code: "invalid", message } });

function parseDismissReason(body: unknown): { ok: true; reason: string | null } | { ok: false; response: MockResponse } {
  if (body === undefined) return { ok: true, reason: null };
  if (typeof body !== "object" || body === null || Array.isArray(body)) {
    return { ok: false, response: invalid("an object is required") };
  }
  const fields = body as Record<string, unknown>;
  if (Object.keys(fields).some((k) => k !== "reason")) {
    return { ok: false, response: invalid("only reason is accepted") };
  }
  const raw = fields.reason;
  if (raw === undefined || raw === null) return { ok: true, reason: null };
  if (typeof raw !== "string") return { ok: false, response: invalid("reason must be a string") };
  if (/[\r\n]/.test(raw)) return { ok: false, response: invalid("reason must be a single line") };
  const trimmed = raw.trim();
  if (trimmed === "") return { ok: true, reason: null };
  if ([...trimmed].length > 200) return { ok: false, response: invalid("reason is at most 200 characters") };
  return { ok: true, reason: trimmed };
}

const LANE_TOKEN_RE = /^[a-z0-9][a-z0-9._-]{0,63}$/;
const ADD_LANE_KEYS = new Set(["role", "lane", "engine", "tier", "instructions", "when"]);
const badInput = (message: string): MockResponse => ({ status: 400, body: { code: "invalid", message } });

function parseAddLaneBody(body: unknown):
  | { ok: true; lane: string; when: "now" | "next_round"; engine?: string; tier?: "standard" | "lead"; instructions?: string }
  | { ok: false; response: MockResponse } {
  if (typeof body !== "object" || body === null || Array.isArray(body)) {
    return { ok: false, response: badInput("an object is required") };
  }
  const fields = body as Record<string, unknown>;
  const extra = Object.keys(fields).find((k) => !ADD_LANE_KEYS.has(k));
  if (extra) return { ok: false, response: badInput(`${extra}: not accepted`) };

  const role = fields.role === undefined || fields.role === null ? null : typeof fields.role === "string" ? fields.role : null;
  if (fields.role !== undefined && fields.role !== null && typeof fields.role !== "string") {
    return { ok: false, response: badInput("role must be a string") };
  }
  const laneField = fields.lane === undefined || fields.lane === null ? null : typeof fields.lane === "string" ? fields.lane : null;
  if (fields.lane !== undefined && fields.lane !== null && typeof fields.lane !== "string") {
    return { ok: false, response: badInput("lane must be a string") };
  }
  if (role !== null && laneField !== null && role !== laneField) {
    return { ok: false, response: badInput("role and lane must match when both are provided") };
  }
  const lane = role ?? laneField ?? "";
  if (!LANE_TOKEN_RE.test(lane)) {
    return { ok: false, response: badInput("lane must be a valid crew token") };
  }

  let instructions: string | undefined;
  if (fields.instructions !== undefined && fields.instructions !== null) {
    if (typeof fields.instructions !== "string") return { ok: false, response: badInput("instructions must be a string") };
    const trimmed = fields.instructions.trim();
    if (!trimmed || [...trimmed].length > 1000) {
      return { ok: false, response: badInput("instructions must be 1 to 1000 characters") };
    }
    instructions = trimmed;
  }

  let engine: string | undefined;
  if (fields.engine !== undefined && fields.engine !== null) {
    if (typeof fields.engine !== "string") return { ok: false, response: badInput("engine must be a string") };
    const trimmed = fields.engine.trim();
    if (!LANE_TOKEN_RE.test(trimmed)) return { ok: false, response: badInput("engine must be a valid crew token") };
    engine = trimmed;
  }

  let tier: "standard" | "lead" | undefined;
  if (fields.tier !== undefined && fields.tier !== null) {
    if (fields.tier !== "standard" && fields.tier !== "lead") {
      return { ok: false, response: badInput("tier must be standard or lead") };
    }
    tier = fields.tier;
  }
  if (tier === "standard" && lane === "security") {
    return { ok: false, response: badInput("security and locked lanes require the lead tier") };
  }

  let when: "now" | "next_round" = "now";
  if (fields.when !== undefined && fields.when !== null) {
    if (fields.when !== "now" && fields.when !== "next_round") {
      return { ok: false, response: badInput("when must be now or next_round") };
    }
    when = fields.when;
  }

  return { ok: true, lane, when, engine, tier, instructions };
}

/** Stateful Flow mock factory so each `createMockApi()` instance owns isolated finding dismissals and queued lanes across `reset()`. */
export function createFlowMock(lookupTaskState?: (scenario: string, id: string) => string | null) {
  const dismissals = new Map<string, FlowFindingDismissal>();
  const queuedLanes = new Map<string, Set<string>>();
  let laneSeq = 1;

  const withDismissals = (sample: Sample): Sample => {
    if (dismissals.size === 0) return sample;
    let changed = false;
    const findings: FlowFinding[] = sample.detail.findings.map((finding) => {
      const dismissal = dismissals.get(finding.id);
      if (!dismissal) return finding;
      changed = true;
      return { ...finding, status: "dismissed", check: "unchecked", blocks: false, dismissed: dismissal };
    });
    if (!changed) return sample;
    const lanes = sample.detail.lanes.map((lane) => {
      const ofLane = findings.filter((f) => f.lane === lane.lane && f.status !== "dismissed");
      return {
        ...lane,
        confirmed: ofLane.filter((f) => f.check === "confirmed").length,
        unconfirmed: ofLane.filter((f) => f.check === "unconfirmed").length,
      };
    });
    return { ...sample, detail: { ...sample.detail, findings, lanes } };
  };

  return {
    reset() {
      dismissals.clear();
      queuedLanes.clear();
      laneSeq = 1;
    },
    handle(scenario: string, method: string, path: string, query: URLSearchParams, body?: unknown): MockResponse | null {
      if (!path.startsWith("/api/crew/flow/") || !(scenario === "crew" || scenario.startsWith("crew-"))) return null;
      const baseAll = scenario === "crew-invoice" ? [invoiceAssignment()]
        : scenario === "crew-decisions" ? [invoiceDecisions()]
        : scenario === "crew-flow-many" ? many() : scenario === "crew-flow-empty" ? [] : samples();
      if (method === "POST") {
        const addLaneId = /^\/api\/crew\/flow\/tasks\/([^/]+)\/lanes$/.exec(path)?.[1];
        if (addLaneId) {
          const taskId = decodeURIComponent(addLaneId);
          if (!taskId || taskId.includes("..") || taskId.includes("/")) {
            return badInput("invalid task id");
          }
          const parsed = parseAddLaneBody(body);
          if (!parsed.ok) return parsed.response;
          const flowSample = [...baseAll, ...many()].find((one) => one.row.id === taskId);
          const taskState = flowSample
            ? (scenario.startsWith("crew-review-") && flowSample.row.id === "task-redirect" ? "passed" : flowSample.row.state)
            : lookupTaskState?.(scenario, taskId) ?? null;
          if (!taskState) return missing("task");
          if (taskState === "stopped" || taskState === "cancelled") {
            return {
              status: 409,
              body: { code: "task_ended", message: `Cannot add a review lane to a ${taskState} task.` },
            };
          }
          if (parsed.when === "now" && taskState !== "passed") {
            return {
              status: 409,
              body: { code: "task_not_passed", message: `Task is ${taskState}; wait until it passes or queue with when: next_round.` },
            };
          }
          if (parsed.when === "next_round") {
            const set = queuedLanes.get(taskId) ?? new Set<string>();
            if (set.has(parsed.lane)) {
              return {
                status: 409,
                body: { code: "lane_already_queued", message: `Lane ${parsed.lane} is already queued for the next round.` },
              };
            }
            set.add(parsed.lane);
            queuedLanes.set(taskId, set);
            return {
              status: 201,
              body: {
                task: taskId,
                id: `lane-${laneSeq++}`,
                lane: parsed.lane,
                when: "next_round",
                state: "queued",
                after_pass: taskState === "passed",
                added_by: "person",
                started: false,
              },
            };
          }
          return {
            status: 201,
            body: {
              task: taskId,
              id: `lane-${laneSeq++}`,
              lane: parsed.lane,
              when: "now",
              after_pass: true,
              added_by: "person",
              started: true,
              lane_task_id: `${taskId}-lane-${parsed.lane}`,
              routed: true,
            },
          };
        }
        const dismissId = /^\/api\/crew\/flow\/findings\/([^/]+)\/dismiss$/.exec(path)?.[1];
        if (dismissId) {
          const findingId = decodeURIComponent(dismissId);
          if (!findingId || findingId.includes("..") || findingId.includes("/")) {
            return invalid("invalid finding id");
          }
          const parsedReason = parseDismissReason(body);
          if (!parsedReason.ok) return parsedReason.response;
          const all = baseAll.map(withDismissals);
          for (const one of [...all, ...many()]) {
            const finding = one.detail.findings.find((f) => f.id === findingId);
            if (!finding) continue;
            if (finding.lane === "finding_check" || finding.check === "finding_check") {
              return missing("finding");
            }
            let dismissal = dismissals.get(findingId);
            if (!dismissal) {
              dismissal = { reason: parsedReason.reason, at: Math.floor(Date.now() / 1000) };
              dismissals.set(findingId, dismissal);
            }
            return {
              status: 200,
              body: {
                task: one.row.id,
                finding: findingId,
                lane: finding.lane,
                dismissal,
              },
            };
          }
          return missing("finding");
        }
        const verifyId = /^\/api\/crew\/flow\/runs\/([^/]+)\/verify$/.exec(path)?.[1];
        if (!verifyId) return null;
        const found = [...baseAll, ...many()].find((one) => one.row.id === decodeURIComponent(verifyId));
        if (!found) return missing("task");
        const verifyBody: FlowRunVerifyResult = found.run?.finished
          ? { status: "verified", signed_at: found.row.updated_at }
          : { status: "unsigned", signed_at: null };
        return { status: 200, body: verifyBody };
      }
      if (method !== "GET") return null;
      const truncated = scenario === "crew-flow-truncated";
      const all = baseAll.map(withDismissals);
      if (scenario.startsWith("crew-review-")) {
        const sample = all.find((s) => s.row.id === "task-redirect");
        if (sample) {
          sample.row.state = "passed";
          if (scenario === "crew-review-remove") sample.row.name = "Review dependency licences";
          sample.row.cells = line({ brief:"done",route:"done",build:"done",checks:["done",{passed:3,of:3}],code:"done",security:scenario === "crew-review-consent" ? "needs_you" : "running" });
          // The sample row ends here, so its Run page read is final and carries the texts the service withholds while it runs.
          if (sample.run) {
            sample.run = {
              ...sample.run,
              state: sample.row.state,
              finished: true,
              checks: sample.run.checks.map((check, at) => ({
                ...check,
                label: at === 0 ? "pnpm lint" : "pnpm test auth",
                proves: at === 0 ? "The changed files follow the style rules." : "next=//evil.com is rejected.",
              })),
            };
          }
          sample.detail.lanes = sample.detail.lanes.filter((l) => l.group !== "security");
          if (scenario === "crew-review-consent") {
            sample.detail.review_consents = [{ id:"consent-preview",task:sample.row.id,lane:"security",commit:"a41c9e2c0ffee0123456789abcdef0123456789a",round:1,engine:"claude",model:"Opus 5.5",state:"waiting",expires_unix:4102444800,can_answer:true }];
          } else if (scenario !== "crew-review-remove") {
            sample.detail.lanes.push({ lane:"security",group:"security",task:"task-same-engine",round:1,state:"running",engine:"claude",model:"Opus 5.5",tier:"lead",findings:0,confirmed:0,unconfirmed:0,same_engine:true,same_engine_allowed_by:scenario === "crew-review-full" ? "autopilot_full" : "person_once" });
            sample.detail.same_engine_security_high = true;
          }
        }
      }
      if (path === "/api/crew/flow/crews") {
        if (scenario === "crew-empty") return { status: 200, body: { crews: [], total: 0, next_offset: null } satisfies FlowCrewList };
        const crews = [
          { id: MOCK_CREW, label: MOCK_CREW.slice(0, 12), tasks: all.length, finished: all.filter((one) => one.row.state === "passed").length, updated_at: "2026-11-07T14:02:30Z" },
          ...(scenario === "crew" ? [{ id: MOCK_CREW_TWO, label: MOCK_CREW_TWO.slice(0, 12), tasks: 1, finished: 0, updated_at: "2026-11-06T09:00:00Z" }] : []),
        ];
        return { status: 200, body: { crews, total: crews.length, next_offset: null } satisfies FlowCrewList };
      }
      if (path === "/api/crew/flow/tasks") {
        const crew = query.get("crew");
        if (!crew) return invalid("crew is required");
        const filter = (query.get("filter") ?? "all") as FlowFilter;
        if (!["all", "needs_you", "reviewing", "failed", "passed"].includes(filter)) return invalid("that filter is not one of the list");
        const mine = crew === MOCK_CREW ? all : crew === MOCK_CREW_TWO ? [samples()[4]!] : null;
        if (!mine) return missing("crew");
        const counts: FlowCounts = { all: mine.length, needs_you: 0, reviewing: 0, failed: 0, passed: 0 };
        for (const one of mine) {
          counts.needs_you += Number(inFilter(one.row, "needs_you"));
          counts.reviewing += Number(inFilter(one.row, "reviewing"));
          counts.failed += Number(inFilter(one.row, "failed"));
          counts.passed += Number(inFilter(one.row, "passed"));
        }
        const needle = (query.get("q") ?? "").trim().toLowerCase();
        const engine = query.get("engine");
        const matched = mine
          .map((one) => one.row)
          .filter((one) => inFilter(one, filter) && (!engine || one.engine === engine) && (!needle || `${one.name} ${one.kind} ${one.engine ?? ""}`.toLowerCase().includes(needle)));
        // A row that needs the person rises to the top; the order inside each group stays as listed.
        matched.sort((a, b) => Number(inFilter(b, "needs_you")) - Number(inFilter(a, "needs_you")));
        const limit = Number(query.get("limit") ?? 50);
        const offset = Number(query.get("offset") ?? 0);
        const end = Math.min(offset + limit, matched.length);
        const bodyOut: FlowTaskList = { crew, counts, tasks: matched.slice(offset, end), total: matched.length, next_offset: end < matched.length ? end : null, truncated };
        return { status: 200, body: bodyOut };
      }
      if (path === "/api/crew/flow/run-link") {
        const project = query.get("project");
        if (!project) return invalid("project is required");
        const raw = query.get("number");
        if (raw === null || !/^\d+$/.test(raw)) return invalid("number is required");
        const number = Number(raw);
        // One sample task published the first project's #142; every other pull request has no Crew task behind it.
        const linked = project === MOCK_LINK_PROJECT ? all.find((one) => one.run?.pull?.number === number) : undefined;
        return linked ? { status: 200, body: { task: linked.row.id } satisfies FlowRunLink } : missing("run link");
      }
      const laneMatch = /^\/api\/crew\/flow\/tasks\/([^/]+)\/lanes\/([^/]+)$/.exec(path);
      if (laneMatch) {
        const found = [...all, ...many()].find((one) => one.row.id === decodeURIComponent(laneMatch[1]!));
        if (!found) return missing("task");
        const laneName = decodeURIComponent(laneMatch[2]!);
        const laneRow = found.detail.lanes.find((l) => l.lane === laneName);
        if (!laneRow) return missing("lane");
        const checksCell = found.row.cells.find((c) => c.stage === "checks");
        const diff = found.artifacts?.diff ?? (laneRow.commit ? SAMPLE_DIFF : null);
        const diff_absent = diff ? null : (found.artifacts?.diff_absent ?? (laneRow.commit ? "unreadable" : "no_commit"));
        const rule: FlowLaneRule = laneName === "security"
          ? {
              by_rule: true,
              locked: true,
              when_paths: ["auth/**"],
              rules: [{ title: "security", source_path: ".orbyn/crew.json", locked: true, when_paths: ["auth/**"] }],
            }
          : laneName === "Correctness"
            ? {
                by_rule: true,
                locked: false,
                when_paths: null,
                rules: [{ title: "Correctness", source_path: ".orbyn/crew.json", locked: false, when_paths: null }],
              }
            : { by_rule: false, locked: false, when_paths: null, rules: [] };
        const hostile = scenario === "crew-flow-hostile";
        const laneOut = hostile ? { ...laneRow, thread: HOSTILE.thread, worktree: HOSTILE.worktree } : laneRow;
        const findingsOut = found.detail.findings
          .filter((f) => f.lane === laneName)
          .map((f) => (hostile ? { ...f, body: HOSTILE.body, text: HOSTILE.text } : f));
        const laneRoute: FlowRoute | null = laneRow.engine
          ? {
              engine: laneRow.engine,
              model: laneRow.model ?? "",
              tier: laneRow.tier ?? "lead",
              rejected:
                laneName === "security" || laneName === "Correctness"
                  ? [{ engine: "claude", why: "same_engine_refused", reason: "Refused because the author ran on claude." }]
                  : [],
            }
          : null;
        const workerBranch =
          found.artifactDiff?.branch ??
          (found.row.id === "task-redirect" ? "crew/redirect-fix" : found.row.id === "task-stopped" ? "crew/login-rate-limit" : null);
        const workerThreadId =
          found.row.id === "task-redirect" ? "thread-worker-redirect" : found.row.id === "task-stopped" ? "thread-worker-stopped" : null;
        const laneBody: FlowLaneDetail = {
          crew: MOCK_CREW,
          task: found.row.id,
          lane: laneOut,
          given: {
            purpose: found.detail.brief.purpose,
            commit: laneRow.commit ?? null,
            checks_passed: checksCell?.passed ?? null,
            checks_of: checksCell?.of ?? null,
            diff,
            diff_absent,
            read_only_checkout: true,
            author_transcript_shared: false,
          },
          rule,
          rule_absent: null,
          findings: findingsOut,
          worker_branch: workerBranch,
          worker_thread_id: workerThreadId,
          worker_thread_title: workerThreadId ? found.row.name : null,
          lane_thread_id: laneRow.task ? `thread-${laneRow.task}` : null,
          lane_thread_title: laneRow.task ? `${laneRow.lane} review: ${found.row.name}` : null,
          route: laneRoute,
          truncated,
        };
        return { status: 200, body: laneBody };
      }
      const artifactDiffId = /^\/api\/crew\/flow\/tasks\/([^/]+)\/artifacts\/diff$/.exec(path)?.[1];
      if (artifactDiffId) {
        const found = [...all, ...many()].find((one) => one.row.id === decodeURIComponent(artifactDiffId));
        if (!found) return missing("task");
        return found.artifactDiff ? { status: 200, body: found.artifactDiff } : missing("artifact diff");
      }
      const artifactsId = /^\/api\/crew\/flow\/tasks\/([^/]+)\/artifacts$/.exec(path)?.[1];
      if (artifactsId) {
        const found = [...all, ...many()].find((one) => one.row.id === decodeURIComponent(artifactsId));
        if (!found) return missing("task");
        return found.artifacts ? { status: 200, body: found.artifacts } : missing("artifacts");
      }
      const gatesId = /^\/api\/crew\/flow\/tasks\/([^/]+)\/gates$/.exec(path)?.[1];
      if (gatesId) {
        const found = [...all, ...many()].find((one) => one.row.id === decodeURIComponent(gatesId));
        if (!found) return missing("task");
        const finished = ["passed", "stopped", "cancelled"].includes(found.row.state);
        const baseGates: FlowTaskGates = found.gates ?? {
          crew: MOCK_CREW,
          task: found.row.id,
          finished,
          truncated: false,
          gates: found.detail.gates.map((gate) => ({
            stage: gate.stage,
            rule: gate.stage === "checks" ? "Checks" : gate.stage === "finding_check" ? "Finding check" : gate.stage === "merge" ? "Merge queue" : gate.lane ? `Review · ${gate.lane}` : "Review",
            decider: gate.decided_by === "confirmed_finding" ? "finding" : gate.decided_by,
            outcome: gate.decision,
            commit: gate.decided_by === "person" ? null : RUN_COMMIT,
            lane: gate.lane ?? null,
            reason: finished ? gate.reason ?? null : null,
            at: gate.at,
          })),
        };
        const gatesBody: FlowTaskGates = scenario === "crew-flow-leak"
          ? { ...baseGates, gates: baseGates.gates.map((gate) => ({ ...gate, reason: "A reason for a task that is not over" })) }
          : baseGates;
        return { status: 200, body: gatesBody };
      }
      const runId = /^\/api\/crew\/flow\/tasks\/([^/]+)\/run$/.exec(path)?.[1];
      if (runId) {
        const found = [...all, ...many()].find((one) => one.row.id === decodeURIComponent(runId));
        if (!found) return missing("task");
        return found.run ? { status: 200, body: found.run } : missing("run");
      }
      const id = /^\/api\/crew\/flow\/tasks\/([^/]+)$/.exec(path)?.[1];
      if (id) {
        const found = [...all, ...many()].find((one) => one.row.id === decodeURIComponent(id));
        if (!found) return missing("task");
        const leaked = scenario === "crew-flow-leak" ? found.detail.gates.map((gate) => ({ ...gate, reason: "A reason for a task that is not over" })) : found.detail.gates;
        const hostile = scenario === "crew-flow-hostile";
        const detail = hostile
          ? { ...found.detail, lanes: found.detail.lanes.map((lane) => ({ ...lane, thread: HOSTILE.thread, worktree: HOSTILE.worktree })), findings: found.detail.findings.map((finding) => ({ ...finding, body: HOSTILE.body, text: HOSTILE.text })) }
          : found.detail;
        const taskBody: FlowTaskDetail = { crew: MOCK_CREW, row: found.row, ...detail, gates: leaked, truncated: false };
        return { status: 200, body: taskBody };
      }
      return null;
    },
  };
}

const defaultFlowMock = createFlowMock();

/** The answer for a Flow read or dismiss write, or null when the route is not one of these (or Crew is off). */
export function flowMock(scenario: string, method: string, path: string, query: URLSearchParams, body?: unknown): MockResponse | null {
  return defaultFlowMock.handle(scenario, method, path, query, body);
}
