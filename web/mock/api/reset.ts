import * as fixtures from "../fixtures.ts";
import { resetIdeMock } from "../ide/index.ts";
import { customModels, instanceEngines, providerInstances } from "../instances.ts";
import { resetMapMock } from "../map.ts";
import { WORKSPACE_BINDING_SECRETS, workspaceCustomModels, workspaceEngines, workspaceModelLists, workspaceProviderInstances } from "../providers/providerWorkspace.ts";
import { resetProviderWorkspaceState } from "../providers/workspaceConfig.ts";
import { resetProviderSetupState } from "../providers/workspaceSetup.ts";
import { seedInstanceSecret } from "./routesSettings.ts";
import { seedInvoicePlan, seedThreadPlan } from "../sessionPlans.ts";
import { appendMonitoringSample } from "../crew/monitoring.ts";
import { planRestoreWorkerLog } from "../crew/sessionViewGeneric.ts";
import { appendPlanEEvents, appendRestoreEvents, appendSkillInventorySample, delegatedWorkExplainLog } from "../crew/sessionViewShared.ts";
import { consentDemoApproval } from "./consentDemo.ts";
import type { MockContext } from "./state.ts";
import type { Scenario } from "./types.ts";
import { orgBillingConnectionsForScenario } from "../fixtures/usageScenarios.ts";

/** Round-25 scenarios: native policy fixtures live in workspaceNativePolicy.ts; listed here so preview/QA can discover them. */
export const MCP_PERMISSIONS_SCENARIOS = [
  "providers-mcp-permissions",
  "providers-mcp-permissions-locked",
  "providers-mcp-permissions-unknown",
  "providers-mcp-permissions-absent",
  "providers-mcp-permissions-empty",
  "providers-mcp-permissions-missing",
  "providers-mcp-permissions-omitted",
  "providers-mcp-permissions-claude-no-project",
] as const;
/** Round-27 scenarios: Codex approval_policy/sandbox_mode editing through config ownership (W6 Pass 636 frames). */
export const CODEX_POLICY_SCENARIOS = [
  "providers-codex-policy",
  "providers-codex-policy-previous",
  "providers-codex-policy-validation",
  "providers-codex-policy-invalid",
  "providers-codex-policy-empty",
  "providers-codex-policy-missing",
  "providers-codex-policy-locked",
  "providers-codex-policy-unknown",
  "providers-codex-policy-fallback",
  "providers-codex-policy-isolated",
  "providers-codex-policy-structured",
] as const;
/** Round-28 scenarios: Codex MCP server editing through config ownership (W6 Pass 637 frames). */
export const CODEX_MCP_SCENARIOS = [
  "providers-codex-mcp",
  "providers-codex-mcp-add",
  "providers-codex-mcp-preview",
  "providers-codex-mcp-applied",
  "providers-codex-mcp-validation",
  "providers-codex-mcp-locked",
  "providers-codex-mcp-unknown",
  "providers-codex-mcp-fallback",
  "providers-codex-mcp-structured",
  "providers-codex-mcp-empty",
  "providers-codex-mcp-missing",
  "providers-codex-mcp-previous",
  "providers-codex-mcp-narrow",
] as const;

export function resetMockContext(ctx: MockContext, next: Scenario = "default"): void {
    ctx.sessionPlans.clear();
    for (const timer of ctx.timers) clearTimeout(timer);
    ctx.timers.clear();
    ctx.scenario = next;
    ctx.orgBillingConnections = orgBillingConnectionsForScenario(next);
    ctx.queued = [];
    ctx.uploadedAttachments = [];
    resetProviderWorkspaceState(ctx, next);
    resetProviderSetupState(ctx, next);
    ctx.accountMock.reset(next === "account");
    ctx.crewMock.reset(next);
    ctx.crewBriefMock.reset();
    ctx.crewNextgenMock.reset(next);
    const restoreScenario = next.startsWith("crew-restore-context");
    const planEScenario = next === "crew-plan-e" || restoreScenario;
    const goalsScenario = next === "crew-goals" || next === "crew-wake-suppression";
    ctx.crewChannelMock.reset(goalsScenario || next === "crew-crash-loop" || planEScenario, next === "crew-needs-choice", goalsScenario || planEScenario);
    if (next === "crew-continuity") {
      const current = ctx.crewChannelMock.handle("GET", "/api/crew/projects/p-app/profile")!.body as Record<string, unknown>;
      ctx.crewChannelMock.handle("PUT", "/api/crew/projects/p-app/profile", {
        ...current, state: "ready", execution_policy: { version: 1, mode: "continuous" }, chief_wake_ceiling: 20,
      });
    }
    ctx.codeModeMock.reset();
    ctx.capacityMock.reset(next);
    ctx.oracleMock.reset(next);
    ctx.escapesMock.reset(next);
    ctx.lessonsMock.reset(next);
    ctx.proposalsMock.reset(next);
    ctx.backtestMock.reset(next);
    ctx.backgroundMock.reset(next);
    ctx.needsYouMock.reset();
    ctx.crewNotifyMock.reset();
    ctx.workflowsMock.reset();
    ctx.reviewControlsMock.reset(next);
    ctx.flowStateMock.reset();
    resetMapMock();
    ctx.secretsMock.reset();
    ctx.vaultMock.reset();
    ctx.terminalsMock.reset();
    ctx.explorerRoute.reset();
    resetIdeMock(ctx);
    ctx.questionsMock.reset();
    ctx.foldersMock.reset();
    ctx.keybindingsMock.resetView(
      next === "keybindings-reset-moved" ? "moved" : next === "keybindings-reset-clash" ? "clash" : "default",
    );
    ctx.deviceToolsMock.reset();
    ctx.pluginsMock.reset();
    ctx.memoryMock.reset();
    ctx.digestScheduleMock.reset();
    ctx.engineHostMock.reset();
    if (next === "plugins-overview-error") {
      ctx.pluginsMock.setOverviewError("Couldn't load plugins. The plugin service did not answer.");
    }
    if (next === "crew-direct-failed-start" || next === "crew-direct-failed-start-code") ctx.crewChannelMock.seedFailedStart(next === "crew-direct-failed-start-code");
    ctx.cleanupPreviewOverride = null;
    ctx.cleanupRunEntries = null;
    ctx.signedIn = false;
    ctx.infoPatch = {};
    ctx.modelLists = {};
    ctx.harnessMock.reset();
    ctx.antigravity = {
      instance_id: "antigravity",
      auth_method: "oauth-personal",
      signed_in: false,
      gcp_project: null,
      gcp_location: null,
      gemini_key_saved: false,
      vertex_key_saved: false,
      auth_flow: { phase: "idle", authorization_url: null, message: null },
      runtime: { installed: false, source: "none", version: null, path: null, managed_installed: false, managed_version: null },
    };
    ctx.idCounter = 0;
    ctx.preferenceValues = {};
    ctx.preferenceOverrides = {};
    ctx.failures = [];
    ctx.clones = [];
    ctx.importedHistory.clear();
    ctx.importedNative.clear();
    ctx.nativeDeleted.clear();
    ctx.diagnosticsPatch = {};
    ctx.recentRequests = { requests: [] };
    ctx.groupedProjects = [];
    ctx.nativeCounts.clear();
    ctx.foundPrograms = [];
    ctx.cloneError = null;
    ctx.reviewsSent.clear();
    ctx.detailsReads = 0;
    ctx.delayMs = 0;
    const blank = next === "empty" || next === "first-run" || next === "no-skills";
    ctx.projects = blank ? [] : structuredClone(fixtures.projects);
    // Autopilot by area is drawn for one repository (the design has a separate frame for several): its scenarios keep the first project.
    if (next.startsWith("crew-step-watch-")) ctx.projects = ctx.projects.map((p) => p.id === "p-app" ? { ...p, name: "Billing" } : p);
    if (next.startsWith("crew-areas")) ctx.projects = ctx.projects.slice(0, 1);
    ctx.threads = blank ? [] : fixtures.threads();
    ctx.stepWatches.reset(next, ctx.sessionPlans, ctx.threads);
    if (next === "settings-checkouts") {
      ctx.projects = [...ctx.projects, { id: "p-app-fix", name: "orbyn-engineering-app (fix-login)", path: "/Users/dev/code/orbyn-engineering-app-wt/fix-login",
        trusted: true, is_git: true, managed: false, scratch: false, created_at: fixtures.projects[0]!.created_at }];
    }
    if (next === "transcript-imported") ctx.threads = [...ctx.threads, fixtures.importedThread()];
    ctx.approvals = blank ? [] : fixtures.pendingApprovals();
    ctx.tasks = blank ? [] : fixtures.scheduledTasks();
    ctx.cursorSends = 0;
    if (next === "cursor-thread") ctx.threads = ctx.threads.map((t) => (t.id === "t-bg-stopped" ? { ...t, engine: "cursor" } : t));
    ctx.browserProfiles = next === "browser-profiles"
      ? [
          { id: "bp-work", name: "Work", in_use: true },
          { id: "bp-personal", name: "Personal sign-ins", in_use: false },
          { id: "bp-long", name: "Staging environment for the checkout flow with the long customer name", in_use: false },
        ]
      : [];
    ctx.logs = blank ? {} : fixtures.logs();
    if (next === "invoice-outcome" || next === "invoice-skills") {
      const events = next === "invoice-skills" ? fixtures.invoiceSkillsLog() : fixtures.invoiceOutcomeLog();
      ctx.logs["t-done"] = events;
      ctx.threads = ctx.threads.map((thread) => thread.id === "t-done"
        ? { ...thread, title: "Check invoice dates", created_at: events[0]!.ts, updated_at: events.at(-1)!.ts } : thread);
    }
    if (next === "invoice-receipt") {
      seedInvoicePlan(ctx.sessionPlans);
      ctx.logs["t-done"] = fixtures.invoiceLog(true);
      ctx.threads = ctx.threads.map((thread) => thread.id === "t-done"
        ? { ...thread, engine: "codex", model: null, title: "Check invoice dates", created_at: fixtures.iso(-16400), updated_at: fixtures.iso(-90) }
        : thread);
    }
    if (next === "invoice-jump") {
      seedInvoicePlan(ctx.sessionPlans);
      ctx.threads = ctx.threads.map((thread) => {
        if (thread.id !== "t-done" && thread.id !== "t-empty") return thread;
        const branch = thread.id === "t-done" ? "fix/dates" : "fix/receipts";
        const path = `${thread.cwd}/.worktrees/${thread.id}`;
        return { ...thread, title: "Check invoice dates", cwd: path, worktree: { path, branch, base: "main" },
          updated_at: fixtures.iso(thread.id === "t-done" ? -90 : -1680) };
      });
      ctx.logs["t-done"] = fixtures.invoiceLog();
    }
    if (next === "invoice-session" || next === "invoice-plan" || next === "crew-invoice" || next === "crew-decisions" || next.startsWith("crew-step-watch-")) {
      ctx.logs["t-done"] = fixtures.invoiceLog();
      ctx.threads = ctx.threads.map((thread) => thread.id === "t-done"
        ? { ...thread, title: "Check invoice dates", created_at: fixtures.iso(-16400), updated_at: fixtures.iso(-90) } : thread);
      if (next === "invoice-plan") seedInvoicePlan(ctx.sessionPlans);
      if (next === "crew-decisions") ctx.crewChannelMock.seedInvoice(ctx.threads.map((thread) => thread.id), false);
      if (next === "crew-invoice") {
        for (const { thread, events } of fixtures.invoiceWorkers()) {
          ctx.threads.push(thread);
          ctx.logs[thread.id] = events;
        }
        ctx.crewChannelMock.seedInvoice(ctx.threads.filter((thread) => thread.project_id === "p-app").map((thread) => thread.id));
        ctx.failures.push({ path: "/api/crew/threads/t-approval/bots", remaining: 1, status: 503,
          code: "unavailable", message: "Could not load this session.", method: "GET" });
      }
    }
    if (next === "crew-fallback" || next === "crew-fallback-malformed") {
      ctx.logs["t-done"] = fixtures.fallbackWarningLog(next === "crew-fallback-malformed");
      ctx.threads = ctx.threads.map((thread) => thread.id === "t-done"
        ? { ...thread, title: "Check invoice dates", created_at: fixtures.iso(-16400), updated_at: fixtures.iso(-90) } : thread);
    }
    if (next === "transcript-imported") ctx.logs["t-imported"] = fixtures.importedLog();
    if (next === "reference") {
      const state = fixtures.referenceState(Date.now());
      ctx.projects = state.projects;
      ctx.threads = state.threads;
      ctx.logs = state.logs;
      ctx.approvals = [];
    }
    if (next === "codemode") {
      // Code Mode (docs/code-mode.md): the first thread shows a search, a describe, a finished run and a paused one with its approval.
      ctx.logs["t-approval"] = fixtures.codeModeLog();
      ctx.approvals = [fixtures.codeModeApproval()];
      ctx.codeModeMock.seedDemo();
    }
    // Round-16 replay fixtures: a Chief plan (To-dos in the thread), a held queued message after
    // the interrupted run (Held after the last run stopped. + Resume), and the invoice plan on
    // crew-invoice so its thread also shows To-dos.
    if (next === "crew" || goalsScenario || next === "crew-crash-loop" || planEScenario) {
      ctx.queued = [{
        id: "q-held-interrupted", thread_id: "t-interrupted",
        prompt: "Backfill the missing audit rows after the crash.", attachment_ids: [], held: true, created_at: ctx.now(),
      }];
      seedThreadPlan(ctx.sessionPlans, "t-interrupted", "interrupted");
      seedThreadPlan(ctx.sessionPlans, "t-done", "event-log");
    }
    if (next === "crew-invoice") seedInvoicePlan(ctx.sessionPlans);
    // Round-16 monitoring sample: a delivered + cleared Chief notice record on t-done's log
    // (context.injection monitoring source + crew.monitoring delivery record).
    if ((next === "crew" || goalsScenario) && ctx.logs["t-done"]) {
      ctx.logs["t-done"] = appendMonitoringSample(ctx.logs["t-done"]!, "t-done");
      if (next === "crew-wake-suppression") {
        const events = ctx.logs["t-done"]!;
        const last = events[events.length - 1]!;
        const at = new Date(2026, 11, 16, 10, 41, 0).toISOString();
        ctx.logs["t-done"] = [...events, {
          seq: events.reduce((max, event) => Math.max(max, event.seq), 0) + 1,
          thread_id: "t-done", run_id: last.run_id || "run", ts: at,
          event: {
            type: "CUSTOM", name: "crew.wake_suppressed",
            value: {
              schema: 1, edge: "ci_recheck", reason: "redundant_unchanged",
              recheck: 1, next_check_secs: 60, useful_work: true, authority_recheck: true, at,
            },
          },
        }];
      }
    }
    // Round-17 F5 restored-plan sample: the running Builder's own thread carries the restored-plan
    // context source and the matching crew.plan_restore applied event (Explain reads these).
    if (planEScenario && ctx.logs["t-done"]) {
      ctx.logs["t-done"] = appendSkillInventorySample(ctx.logs["t-done"]!, "t-done");
    }
    if (next === "crew" || goalsScenario || planEScenario) {
      ctx.logs["w-trace-replay-1"] = planEScenario
        ? (() => {
            const base = appendPlanEEvents(planRestoreWorkerLog("w-trace-replay-1"), "w-trace-replay-1");
            return restoreScenario ? appendRestoreEvents(base, "w-trace-replay-1", next) : base;
          })()
        : planRestoreWorkerLog("w-trace-replay-1");
      // Worker threads for the t-done Builder workers so the bot pane and Explain can read their own log.
      const parent = ctx.threads.find((thread) => thread.id === "t-done");
      if (parent && (goalsScenario || planEScenario) && !ctx.threads.some((thread) => thread.id === "w-trace-replay-1")) {
        ctx.threads = [...ctx.threads, {
          ...parent, id: "w-trace-replay-1", title: "Crew @build", updated_at: ctx.now(), active_run: null, last_run_state: "running",
          lifecycle: { ...parent.lifecycle, parent_thread_id: "t-done", relation: "crew" },
        } as (typeof ctx.threads)[number]];
      }
    }
    if (next === "crew-exact-source") {
      // Synthetic-exact source-session fixture (not a live recording): 10-step plan, 8 shared tasks,
      // 12 jobs, exact two-pane usage counts and a 1-turn Builder worker log.
      seedThreadPlan(ctx.sessionPlans, "t-done", "event-log");
      ctx.logs["w-trace-replay-1"] = planRestoreWorkerLog("w-trace-replay-1");
      const parent = ctx.threads.find((thread) => thread.id === "t-done");
      if (parent && !ctx.threads.some((thread) => thread.id === "w-trace-replay-1")) {
        ctx.threads = [...ctx.threads, { ...parent, id: "w-trace-replay-1", title: "Crew @build", updated_at: ctx.now(), active_run: null, last_run_state: "running", lifecycle: { ...parent.lifecycle, parent_thread_id: "t-done", relation: "crew" } } as (typeof ctx.threads)[number]];
      }
    }
    if (next === "crew-explain-delegated-work") {
      ctx.crewChannelMock.seedExplainBot();
      const parent = ctx.threads.find((thread) => thread.id === "t-approval");
      if (parent && !ctx.threads.some((thread) => thread.id === "w-build")) {
        ctx.threads = [...ctx.threads, { ...parent, id: "w-build", title: "Crew @build", updated_at: ctx.now(), active_run: null, last_run_state: "completed", lifecycle: { ...parent.lifecycle, parent_thread_id: "t-approval", relation: "crew" } } as (typeof ctx.threads)[number]];
      }
      ctx.logs["w-build"] = delegatedWorkExplainLog("w-build");
    }
    if (next === "computer-consent") {
      const computerApproval = consentDemoApproval();
      ctx.pluginsMock.seedConsentDemo();
      ctx.approvals = [
        computerApproval,
        ...ctx.approvals.filter((approval) => approval.thread_id !== "t-approval"),
      ];
      const baseLog = ctx.logs["t-approval"] ?? [];
      const withoutPriorApprovals = baseLog.filter(
        (entry) =>
          entry.event.type !== "ACTIVITY_SNAPSHOT" ||
          entry.event.activityType !== "approval",
      );
      const lastTs = withoutPriorApprovals.at(-1)?.ts ?? fixtures.iso(-340);
      ctx.logs["t-approval"] = fixtures.sequence([
        ...withoutPriorApprovals,
        {
          seq: 0,
          thread_id: "t-approval",
          run_id: "r-approval",
          ts: lastTs,
          event: fixtures.approvalEvent(computerApproval),
        },
      ]);
    }
    ctx.managed = fixtures.workspaceStatus(ctx.projects);
    ctx.failNextSetup = false;
    ctx.updates = fixtures.updateStatus(2);
    if (next === "updates-unconfigured") {
      ctx.updates.app = { ...ctx.updates.app, latest: null, notes: null, can_apply: false, unconfigured: true };
    }
    if (next === "update-unavailable" || next === "update-unavailable-legacy") {
      ctx.updates = fixtures.noChannelUpdates({ legacy: next === "update-unavailable-legacy" });
    }
    ctx.settings = fixtures.serverSettings();
    ctx.failStep = null;
    if (next === "no-skills") ctx.managed = fixtures.workspaceStatus([], false);
    ctx.engines = structuredClone([...fixtures.engines, ...instanceEngines(fixtures.engines)]);
    if (next.startsWith("limits")) {
      const keep = next === "limits-providers"
        ? ["gemini", "aider"]
        : next === "limits-claude"
          ? ["claude"]
          : next === "limits-error"
            ? ["codex", "gemini"]
            : next === "limits-antigravity"
              ? ["claude", "codex", "antigravity"]
              : ["claude", "codex"];
      ctx.engines = ctx.engines.filter((engine) => keep.includes(engine.id));
      for (const engine of ctx.engines) if (engine.id === "codex" && next !== "limits-signedout") engine.auth = "logged_in";
    }
    if (next === "transcript-import" || next === "transcript-imported") {
      ctx.preferenceValues = { ...ctx.preferenceValues, default_engine: "claude", default_model: "", default_effort: "", default_model_options: {}, disabled_engines: [] };
    }
    if (next === "transcript-import-no-default") ctx.preferenceValues = { ...ctx.preferenceValues, disabled_engines: [] };
    // The engine picker's Unmanaged label, on an ACP engine the service says it cannot gate.
    if (next === "crew-engine-picker") {
      ctx.addKiro(["supervised", "auto", "full_access"]);
      ctx.preferenceValues = {
        ...ctx.preferenceValues,
        default_engine: "kiro",
        default_model: "",
        default_effort: "",
        default_model_options: {},
        disabled_engines: [],
      };
    }
    // The unmanaged thread's one mode, notice and labels, on a thread the service says Orbyn cannot gate.
    if (next === "unmanaged-thread") {
      ctx.addKiro(["no_approvals"]);
      ctx.threads = ctx.threads.map((thread) => thread.id === "t-empty"
        ? { ...thread, project_id: "p-app", engine: "kiro", model: "sonnet", lifecycle: { ...(thread.lifecycle ?? fixtures.lifecycle()), permission_mode: "auto" } }
        : thread);
    }
    if (!blank) {
      ctx.preferenceValues = { ...ctx.preferenceValues, text_generation_model: "haiku-5-5", provider_instances: structuredClone(providerInstances), custom_models: structuredClone(customModels) };
      // The project scope's own Codex choice, as the textgen-list frame draws it.
      const firstProject = ctx.projects[0]?.id;
      if (firstProject) ctx.preferenceOverrides[firstProject] = { text_generation_models: { codex: "gpt-5.2-codex" } };
    }
    if (next.startsWith("providers")) {
      ctx.engines = structuredClone(workspaceEngines(next));
      ctx.modelLists = structuredClone(workspaceModelLists(next));
      ctx.preferenceValues = {
        ...ctx.preferenceValues,
        provider_instances: structuredClone(workspaceProviderInstances),
        custom_models: structuredClone(workspaceCustomModels),
      };
      if (next === "providers-binding") {
        for (const seed of WORKSPACE_BINDING_SECRETS) for (const key of seed.keys) seedInstanceSecret(ctx, seed.instance, key);
      }
      // Round-23 favourites: per-account seeds; every other scenario starts with none saved.
      if (next === "providers-models-favourites") ctx.preferenceValues = { ...ctx.preferenceValues, provider_model_favorites: { codex: ["gpt-6-astra", "atlas-custom-1", "custom:atlas-codex"] } };
      else if (next === "providers-models-favourites-error") ctx.preferenceValues = { ...ctx.preferenceValues, provider_model_favorites: { codex: ["gpt-6-astra"] } };
      else if (next === "providers-models-favourites-accounts") ctx.preferenceValues = { ...ctx.preferenceValues, provider_model_favorites: { opencode_work: ["atlas-coder-2"], opencode_personal: ["atlas-mini"] } };
      else if (next === "providers-models-favourites-empty") ctx.preferenceValues = { ...ctx.preferenceValues, provider_model_favorites: {} };
      else if (next === "providers-models-capabilities") ctx.preferenceValues = { ...ctx.preferenceValues, provider_model_favorites: { opencode_work: ["atlas-coder-2"], pi: ["example/atlas-coder-2"] } };
      if ((MCP_PERMISSIONS_SCENARIOS as readonly string[]).includes(next) && next === "providers-mcp-permissions-claude-no-project") ctx.projects = [];
    }
}
