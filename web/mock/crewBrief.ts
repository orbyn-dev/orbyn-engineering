/** Mock of POST /api/crew/tasks and the Crew Next-Gen reads/actions for preview captures and tests. */
import type { CrewTaskFromBrief } from "../src/generated/CrewTaskFromBrief.ts";
import type { CrewTaskFromBriefDone } from "../src/generated/CrewTaskFromBriefDone.ts";
import type { AlwaysOnState } from "../src/generated/AlwaysOnState.ts";
import type { CrewContinuityState } from "../src/generated/CrewContinuityState.ts";
import type { CrewWorkspacesState } from "../src/generated/CrewWorkspacesState.ts";
import type { MockResponse } from "./api.ts";

export interface CrewBriefMock {
  handle(method: string, path: string, body: unknown): MockResponse | null;
  setAnswer(answer: CrewTaskFromBriefDone): void;
  reset(): void;
  readonly lastBody: CrewTaskFromBrief | null;
}
const DEFAULT: CrewTaskFromBriefDone = { task_id: "task-mock-1", card: null };

export function createCrewBriefMock(assign?: (request: CrewTaskFromBrief, answer: CrewTaskFromBriefDone) => MockResponse | null): CrewBriefMock {
  let answer: CrewTaskFromBriefDone = { ...DEFAULT };
  let nextId = 1;
  let lastBody: CrewTaskFromBrief | null = null;
  // Early Preview captures use the existing `crew` scenario. The dedicated `crew-nextgen*`
  // wiring arrives later; never intercept the shared Needs-you list outside that scenario.
  const nextgenFallback = createCrewNextgenMock();
  nextgenFallback.reset("crew-nextgen");
  return {
    handle(method, path, body) {
      if (method !== "POST" || path !== "/api/crew/tasks") {
        return path === "/api/crew/needs-you" ? null : nextgenFallback.handle(method, path, body, new URLSearchParams());
      }
      lastBody = body as CrewTaskFromBrief;
      if (lastBody?.plan_step) {
        const problem = assign?.(lastBody, answer);
        if (problem) return problem;
        const result = { ...answer };
        answer = { task_id: `task-mock-${++nextId}`, card: null };
        return { status: 200, body: result };
      }
      return { status: 200, body: { ...answer } };
    },
    setAnswer(next) { answer = { ...next }; },
    reset() { answer = { ...DEFAULT }; nextId = 1; lastBody = null; nextgenFallback.reset("crew-nextgen"); },
    get lastBody() { return lastBody; },
  };
}

export interface CrewNextgenMock {
  handle(method: string, path: string, body: unknown, query: URLSearchParams): MockResponse | null;
  reset(scenario: string): void;
}
const NG_NOW = "2026-11-07T15:00:00Z";
const item = (id: string, source: string, title: string, summary: string, severity: string) => ({ id, source, title, summary, severity, updatedAt: NG_NOW });
const ok = (body: unknown, status = 200): MockResponse => ({ status, body });
const miss = (message: string): MockResponse => ({ status: 404, body: { code: "not_found", message } });
const rows = (value: unknown): string[] => (Array.isArray(value) ? value.map(String) : []);

export function createCrewNextgenMock(): CrewNextgenMock {
  let scenario = "default";
  let routines: Array<Record<string, unknown>> = [];
  let paused: Array<Record<string, unknown>> = [];
  let features: Array<Record<string, unknown>> = [];
  let decisions: Array<Record<string, unknown>> = [];
  let realityRuns: Array<Record<string, unknown>> = [];
  let continuity: CrewContinuityState = { projectId: "p-app", checkpoints: [], activeHolds: [], policies: [] };
  let workspaces: CrewWorkspacesState = { projectId: "p-app", workspaces: [], grants: [], takeovers: [] };
  let alwaysOn: AlwaysOnState = { projectId: "p-app", observations: [], runnerLeases: [] };
  const reset = (next: string) => {
    scenario = next;
    const chain = (id: string, name: string, triggerKind: string, actionKind: string, requiresApproval: boolean, nextRoutineId?: string) => ({
      id, projectId: "p-app", name, triggerKind, actionKind, requiresApproval, enabled: true, createdBy: "person", createdAt: NG_NOW, updatedAt: NG_NOW, ...(nextRoutineId ? { nextRoutineId } : {}),
    });
    routines = [chain("rt-review", "Check design drift", "design_change", "compare_design_drift", true, "rt-ci"), chain("rt-ci", "Review CI fix", "ci_failure", "independent_review", false)];
    paused = next === "crew-nextgen-proposed" ? [] : [{ routineId: "rt-review", projectId: "p-app", sourceRevision: "a41c9e2", hopCount: 0, status: "paused_for_approval", recordedAt: NG_NOW }];
    const feature = (id: string, featureKey: string, title: string, healthState: string, extra: Record<string, unknown> = {}) => ({
      id, projectId: "p-app", featureKey, title, healthState, boundDecisionIds: [], boundCheckIds: [], boundPaths: [], boundDesignFrames: [], repairAttemptsForRev: 0, watcherEnabled: true, createdAt: NG_NOW, updatedAt: NG_NOW, ...extra,
    });
    features = [
      feature("feat-prefs", "preferences-persist", "Preferences survive restart", "verified", { boundDecisionIds: ["dec-theme"], boundCheckIds: ["chk-pref"], boundPaths: ["src/theme.ts"], verifiedRevision: "a41c9e2", evidenceUri: "artifact://prefs-a41c9e2" }),
      feature("feat-format", "new-format", "New format not checked", "at_risk", { boundPaths: ["export/csv.ts"], lastCheckedAt: NG_NOW }),
      feature("feat-fixture", "previous-fixture", "Previous fixture changed", "invalidated", { repairAttemptsForRev: 1, boundDesignFrames: ["crew-reality-compare"] }),
      feature("feat-smoke", "smoke-test", "Smoke test passed", "restored", { boundCheckIds: ["chk-smoke"], boundDecisionIds: ["dec-theme"], verifiedRevision: "a41c9e2", evidenceUri: "artifact://smoke-a41c9e2", watcherEnabled: next === "crew-nextgen-receipts" }),
    ];
    const themeV1 = {
      id: "dec-theme-v1", decisionId: "dec-theme", versionNum: 1, ruleSummary: "Persist workspace theme preference across restarts.", choiceKind: "custom",
      rationale: "Keeps Light, Dark, and Dim choices intact after reload.", assumptions: [], invalidationConditions: [], lifecycleState: "applicable", sourceKind: "person_direct",
      originRevision: "a41c9e2", approvedBy: "person", createdAt: NG_NOW, scopes: [],
      evidence: [{ id: "ev-theme-1", decisionVersionId: "dec-theme-v1", checkId: "chk-pref", checkKind: "project_test", testedRevision: "a41c9e2", configDigest: "cfg-theme", result: "pass", evidenceUri: "artifact://prefs-a41c9e2", recordedAt: NG_NOW }],
    };
    decisions = [{
      id: "dec-theme", projectId: "p-app", domain: "preferences", settingKey: "theme", title: "Theme rule",
      currentVersionId: themeV1.id, currentVersion: themeV1, versions: [themeV1], createdAt: NG_NOW, updatedAt: NG_NOW,
    }];
    const candidate = (runId: string, id: string, label: string, branch: string, passed: boolean, extra: Record<string, unknown> = {}) => ({
      id, runId, projectId: "p-app", label, worktreeBranch: branch, status: passed ? "passed" : "queued", functionalPassed: passed, existingTestsPassed: passed, migrationCompatible: passed, securityPassed: passed, latencyP95Ms: passed ? 42 : undefined, memoryPeakMb: passed ? 96 : undefined, metrics: {}, createdAt: NG_NOW, updatedAt: NG_NOW, ...extra,
    });
    const proposed = next === "crew-nextgen-proposed";
    const runId = proposed ? "run-proposed" : "run-compared";
    realityRuns = [{
      id: runId, projectId: "p-app", title: "Compare index structures", requirement: "Speed up search queries under 50ms", baseRevision: "a41c9e2", fixtureDigest: "fixture-e421c7",
      criteria: { requireOfflineCompatible: false, requireAccessibilityPassed: false }, timeBudgetSecs: 600, spendBudgetCents: 0, status: proposed ? "proposed" : "no_winner",
      tradeOffSummary: proposed ? "" : "Passing candidates are tied on measured criteria; no automatic winner selected — human selection required.", createdBy: "person", createdAt: NG_NOW, updatedAt: NG_NOW,
      candidates: [
        candidate(runId, runId + "-a", "BTree index", "reality/btree", !proposed),
        candidate(runId, runId + "-b", "Hash index", "reality/hash", !proposed, { latencyP95Ms: proposed ? undefined : 55, memoryPeakMb: proposed ? undefined : 128, offlineCompatible: proposed ? undefined : true }),
      ],
    }];
    continuity = { projectId: "p-app", checkpoints: [{
      id: "ckpt-restart", projectId: "p-app", runId: "run-compared", botId: "builder", objective: "Export invoices", completedSteps: ["unit tests"], changedFiles: ["src/export.ts"], assumptions: [], remainingTasks: ["open PR"], verifiedEvidence: ["48/48 tests"], replaySafety: "after_accept", interruptionReason: "Builder paused after a provider disconnect", status: "paused_for_owner", createdAt: NG_NOW, updatedAt: NG_NOW,
    }], activeHolds: [], policies: [{ projectId: "p-app", botId: "builder", mode: "strict", orderedTargets: [], requireCapabilityParity: true, updatedBy: "person", updatedAt: NG_NOW }] };
    workspaces = { projectId: "p-app", workspaces: [{ id: "ws-1", projectId: "p-app", runId: "run-compared", role: "frontend", worktreePath: "wt/invoice-export", status: "active", createdAt: NG_NOW }], grants: [{ id: "gr-1", projectId: "p-app", role: "reviewer", appId: "wt/invoice-ro", scope: "read", expiresAt: "42m left", grantedBy: "person", createdAt: NG_NOW }], takeovers: [{ workspaceId: "ws-1", active: false, epoch: 7 as unknown as bigint, secretInDom: false }] };
    alwaysOn = { projectId: "p-app", observations: [{ id: "obs-1", projectId: "p-app", kind: "design_drift", sourceKey: "orbyn-designs:crew-activity-receipts", revision: "e7d03bb", dedupKey: "design-drift:receipts", summary: "Frames changed after review", affectedDecisionIds: ["dec-theme"], status: "open", firstSeenAt: NG_NOW, lastSeenAt: NG_NOW }], runnerLeases: [{ projectId: "p-app", jobKey: "step-watch", ownerHost: "laptop-mac", acquiredAt: NG_NOW, expiresAt: "2026-11-07T16:00:00Z", stuckDeadlineAt: "2026-11-07T16:30:00Z" }] };
  };
  const briefing = () => ({
    projectId: "p-app",
    verifiedOutcomes: [item("v-checks", "ledger", "3 checks passed · current head a41c9e2 · Fresh", "Unit, types and lint checks passed on the current head.", "info")],
    unresolvedBlockers: [item("b-approval", "routine", "Approval needed: Check design drift", "Routine paused before mutating step at revision a41c9e2 (hop 0).", "warning")],
    decisionsNeedingAttention: [item("d-style", "decision", "Theme rule v1", "Challenged by offline restart replay.", "warning")],
    discoveredRegressions: [],
    pausedCheckpoints: [item("c-restart", "continuity", "Routine chain paused", "Builder restart interrupted · paused checkpoint has an explicit Continue.", "warning")],
    recommendedNextActions: ["Review paused routine confirmation"], routines, pausedRoutineReceipts: paused, generatedAt: NG_NOW,
  });
  const handle = (method: string, path: string, body: unknown, _query: URLSearchParams): MockResponse | null => {
    if (!scenario.startsWith("crew-nextgen")) return null;
    const seg = path.split("/").filter(Boolean);
    const data = (body ?? {}) as Record<string, unknown>;
    if (method === "GET" && path === "/api/crew/needs-you") {
      const items = [{ id: "prop-format", kind: "repair_proposal", project_id: "p-app", since: NG_NOW, dismissible: false, reason: "bounded repair proposal authorized; independent review required before restoration.", name: "New format not checked" }];
      return ok({ count: items.length, items });
    }
    if (seg[0] !== "api" || seg[1] !== "crew" || seg[2] !== "projects" || !seg[3]) return null;
    const [, , , projectId, head] = seg;
    const id = seg[5];
    const action = seg[6];
    if (head === "briefing" && method === "GET") return ok(briefing());
    if (head === "routines") {
      if (!id && method === "POST") {
        const created = { id: "rt-" + (routines.length + 1), projectId, name: String(data.name ?? ""), triggerKind: String(data.triggerKind ?? "ci_failure"), actionKind: String(data.actionKind ?? "independent_review"), requiresApproval: Boolean(data.requiresApproval), enabled: data.enabled !== false, createdBy: "person", createdAt: NG_NOW, updatedAt: NG_NOW };
        routines = [...routines, created];
        return ok(created, 201);
      }
      if (id && action === "approve" && method === "POST") {
        paused = paused.filter((row) => row.routineId !== id);
        return ok({ routineId: id, projectId, sourceRevision: String(data.sourceRevision ?? ""), hopCount: 0, status: "completed", recordedAt: NG_NOW });
      }
      if (id && action === "link" && method === "POST") {
        const linked = routines.find((row) => row.id === id);
        if (!linked) return miss("Routine not found.");
        const next = data.nextRoutineId ? String(data.nextRoutineId) : undefined;
        routines = routines.map((row) => (row.id === id ? { ...row, ...(next ? { nextRoutineId: next } : {}) } : row));
        return ok(routines.find((row) => row.id === id));
      }
      if (id && !action && method === "DELETE") { routines = routines.filter((row) => row.id !== id); paused = paused.filter((row) => row.routineId !== id); return { status: 204 }; }
      if (method === "GET" && !id) return ok({ projectId, routines, pausedReceipts: paused });
    }
    if (head === "maintenance") {
      if (!id && method === "GET") return ok({ projectId, features });
      if (id === "watcher" && method === "POST") { features = features.map((row) => ({ ...row, watcherEnabled: Boolean(data.enabled) })); return ok({ projectId, features }); }
      if (id === "features" && !action && method === "POST") {
        const created = { id: "feat-" + (features.length + 1), projectId, featureKey: String(data.featureKey ?? ""), title: String(data.title ?? ""), healthState: data.verifiedRevision ? "verified" : "at_risk", boundDecisionIds: rows(data.boundDecisionIds), boundCheckIds: rows(data.boundCheckIds), boundPaths: rows(data.boundPaths), boundDesignFrames: rows(data.boundDesignFrames), repairAttemptsForRev: 0, watcherEnabled: data.watcherEnabled !== false, createdAt: NG_NOW, updatedAt: NG_NOW, ...(data.verifiedRevision ? { verifiedRevision: data.verifiedRevision } : {}), ...(data.evidenceUri ? { evidenceUri: data.evidenceUri } : {}) };
        features = [created, ...features];
        return ok(created, 201);
      }
      if (id === "features" && action && seg[7] === "watcher" && method === "POST") {
        const feature = features.find((row) => row.id === action);
        if (!feature) return miss("Feature not found.");
        Object.assign(feature, { watcherEnabled: Boolean(data.enabled), updatedAt: NG_NOW });
        return ok(feature);
      }
      if (id === "features" && action && seg[7] === "repair" && method === "POST") {
        const proposalId = "prop-" + (features.length + 1);
        const feature = features.find((row) => row.id === action);
        if (feature) feature.repairAttemptsForRev = Number(feature.repairAttemptsForRev ?? 0) + 1;
        return ok({ allowed: true, attemptsForRevision: 1, maxAttempts: 2, requiresIndependentReview: true, reason: "bounded repair proposal authorized; independent review required before restoration.", proposalId });
      }
    }
    if (head === "reality") {
      if (!id && method === "GET") return ok({ projectId, runs: realityRuns });
      if (!id && method === "POST") {
        const runId = "run-" + (realityRuns.length + 1);
        const candidates = (Array.isArray(data.candidates) ? data.candidates : []).map((candidate, index) => {
          const c = candidate as Record<string, unknown>;
          return { id: runId + "-" + (index === 0 ? "a" : "b"), runId, projectId, label: String(c.label ?? ""), worktreeBranch: String(c.worktreeBranch ?? ""), status: "queued", functionalPassed: false, existingTestsPassed: false, migrationCompatible: false, securityPassed: false, metrics: {}, createdAt: NG_NOW, updatedAt: NG_NOW, ...(c.worktreePath ? { worktreePath: String(c.worktreePath) } : {}) };
        });
        const created = { id: runId, projectId, title: String(data.title ?? ""), requirement: String(data.requirement ?? ""), baseRevision: String(data.baseRevision ?? ""), fixtureDigest: String(data.fixtureDigest ?? ""), criteria: data.criteria ?? { requireOfflineCompatible: false, requireAccessibilityPassed: false }, timeBudgetSecs: Number(data.timeBudgetSecs ?? 600), spendBudgetCents: Number(data.spendBudgetCents ?? 0), status: "proposed", tradeOffSummary: "", createdBy: "person", createdAt: NG_NOW, updatedAt: NG_NOW, candidates };
        realityRuns = [created, ...realityRuns];
        return ok(created);
      }
      const run = realityRuns.find((row) => row.id === id);
      if (!run) return miss("Reality run not found.");
      if (!action && method === "GET") return ok(run);
      if (action === "bind" && method === "POST") return ok({ comparisonId: String(data.comparisonId ?? ""), realityRunId: run.id, state: "bound", bindingDigest: "b".repeat(64), updatedAt: NG_NOW });
      if (action === "import" && method === "POST") {
        run.status = "compared"; run.updatedAt = NG_NOW;
        for (const candidate of run.candidates as Array<Record<string, unknown>>) { Object.assign(candidate, { status: "passed", functionalPassed: true, existingTestsPassed: true, migrationCompatible: true, securityPassed: true }); }
        return ok(run);
      }
      if (action === "cancel" && method === "POST") { run.status = "cancelled"; run.updatedAt = NG_NOW; return ok(run); }
    }
    if (head === "decisions") {
      if (!id && method === "GET") return ok({ projectId, decisions });
      const decision = decisions.find((row) => row.id === id);
      if (!decision) return miss("Decision not found.");
      if (action === "supersede" && method === "POST") {
        const versions = (decision.versions as Array<Record<string, unknown>>) ?? [];
        const prev = decision.currentVersion as Record<string, unknown> | undefined;
        if (prev) prev.lifecycleState = "superseded";
        const nextNum = versions.length + 1;
        const nextVersion = {
          id: `${decision.id}-v${nextNum}`, decisionId: decision.id, versionNum: nextNum, predecessorVersionId: prev?.id,
          ruleSummary: String(data.ruleSummary ?? ""), choiceKind: String(data.choiceKind ?? "custom"), rationale: String(data.rationale ?? ""),
          assumptions: [], invalidationConditions: [], lifecycleState: "recorded", sourceKind: "person_direct",
          originRevision: String(data.originRevision ?? prev?.originRevision ?? "a41c9e2"), approvedBy: "person", createdAt: NG_NOW, scopes: [], evidence: [],
        };
        decision.currentVersionId = nextVersion.id;
        decision.currentVersion = nextVersion;
        decision.versions = [...versions, nextVersion];
        decision.updatedAt = NG_NOW;
        return ok(decision);
      }
      if (!action && method === "DELETE") {
        decisions = decisions.filter((row) => row.id !== id);
        return { status: 204 };
      }
    }
    if (head === "continuity" && !id && method === "GET") return ok(continuity);
    if (head === "workspaces" && !id && method === "GET") return ok(workspaces);
    if (head === "always-on" && !id && method === "GET") return ok(alwaysOn);
    return null;
  };
  return { handle, reset };
}
