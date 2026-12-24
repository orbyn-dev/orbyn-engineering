import type {
  AgUiEvent,
  Approval,
  CleanupPreview,
  CleanupReport,
  Diagnostics,
  EngineModels,
  EngineStatus,
  JsonValue,
  Project,
  QueuedMessage,
  ScheduledTask,
  ServerInfo,
  ServerSettings,
  Thread,
  UpdateStatus,
  WireThreadEvent,
  WorkspaceStatus,
} from "../../src/api/types.ts";
import type { InstallOutcome } from "../../src/generated/InstallOutcome.ts";
import type { ProviderEntry } from "../../src/generated/ProviderEntry.ts";
import type { RecentRequests } from "../../src/generated/RecentRequests.ts";
import type { AntigravityStatus } from "../../src/features/settings/providers/antigravity/antigravityApi.ts";
import type { OrgBillingConnection } from "../../src/generated/OrgBillingConnection.ts";
import { createAccountMock } from "../account.ts";
import { createBackgroundMock } from "../background.ts";
import { createBacktestMock } from "../backtest.ts";
import { boardCardState } from "../board.ts";
import { createCapacityMock } from "../capacity.ts";
import { createCodeModeMock } from "../codemode.ts";
import { createCrewMock } from "../crew.ts";
import { createCrewBriefMock, createCrewNextgenMock } from "../crewBrief.ts";
import { createCrewChannelMock } from "../crewChannel.ts";
import { createDeviceToolsMock } from "../deviceTools.ts";
import { createEscapesMock } from "../escapes.ts";
import { createExplorerMock } from "../explorer.ts";
import * as fixtures from "../fixtures.ts";
import { createFlowMock } from "../flow.ts";
import { createFoldersMock } from "../folders.ts";
import { createKeybindingsMock } from "../keybindings.ts";
import { createLessonsMock } from "../lessons.ts";
import { createNeedsYouMock } from "../needsyou.ts";
import { createCrewNotifyMock } from "../crew/notify.ts";
import { createWorkflowsMock } from "./routesWorkflows.ts";
import type { UploadedAttachment } from "../crew/directAttachments.ts";
import { createOracleMock } from "../oracle.ts";
import { preferenceCatalog } from "../preferenceCatalog.ts";
import { createPluginsMock } from "./plugins.ts";
import { createHarnessMock } from "./harness/store.ts";
import { createMemoryMock } from "./memory/store.ts";
import { createDigestScheduleMock, createEngineHostMock } from "./qa/tools.ts";
import { createQuestionsMock } from "../questions.ts";
import { createReviewControlsMock } from "../reviewControls.ts";
import { createSecretsMock } from "../secrets.ts";
import { createVaultMock } from "../vault/index.ts";
import { createSemMock } from "../sem.ts";
import { createSessionPlansMock } from "../sessionPlans.ts";
import { createSkillProposalsMock } from "../skillProposals.ts";
import { createStepWatchesMock } from "../stepWatches.ts";
import { createTerminalsMock } from "../terminals.ts";
import { err, type Failure, type MockOptions, type MockResponse, type Scenario, type Subscriber } from "./types.ts";

export function createMockContext(options: MockOptions = {}) {
  const stepMs = options.stepMs ?? 90;
  const lessonsMock = createLessonsMock();
  const sessionPlans = createSessionPlansMock();

  const ctx = {
    stepMs,
    scenario: "default" as Scenario,
    signedIn: false,
    projects: [] as Project[],
    threads: [] as Thread[],
    approvals: [] as Approval[],
    logs: {} as Record<string, WireThreadEvent[]>,
    engines: [] as EngineStatus[],
    installs: {} as Record<string, InstallOutcome[]>,
    managed: fixtures.workspaceStatus([]) as WorkspaceStatus,
    failNextSetup: false,
    updates: fixtures.updateStatus(2) as UpdateStatus,
    settings: fixtures.serverSettings() as ServerSettings,
    cleanupPreviewOverride: null as CleanupPreview | null,
    cleanupRunEntries: null as CleanupReport["entries"] | null,
    failStep: null as string | null,
    queued: [] as QueuedMessage[],
    uploadedAttachments: [] as UploadedAttachment[],
    savedFiles: new Map<string, { content: string; revision: string; count: number }>(),
    tasks: [] as ScheduledTask[],
    cursorSends: 0,
    browserProfiles: [] as { id: string; name: string; in_use: boolean }[],
    importedHistory: new Map<string, string>(),
    importedNative: new Map<string, string>(),
    nativeDeleted: new Set<string>(),
    diagnosticsPatch: {} as Partial<Diagnostics>,
    recentRequests: { requests: [] } as RecentRequests,
    foundPrograms: [] as ProviderEntry[],
    nativeCounts: new Map<string, { count: number; truncated: boolean }>(),
    groupedProjects: [] as string[],
    hooks: new Set<string>(["task-hook"]),
    failures: [] as Failure[],
    clones: [] as unknown[],
    cloneError: null as string | null,
    reviewsSent: new Map<number, string[]>(),
    detailsReads: 0,
    delayMs: 0,
    idCounter: 0,
    preferenceValues: {} as Record<string, JsonValue>,
    preferenceOverrides: {} as Record<string, Record<string, JsonValue>>,
    orgBillingConnections: [] as OrgBillingConnection[],
    preferenceDefaults: {
      ...preferenceCatalog,
      default_thread_env_mode: "local",
      branch_name_prefix: "feat",
      default_engine: "",
      default_model: "",
      default_effort: "",
      default_model_options: {},
      fallback_model: "",
      disabled_engines: ["cursor", "kimi"],
      auto_thread_titles: true,
      default_permission_mode: "full_access",
      response_streaming_mode: "paragraph",
      pull_request_merge_method: "squash",
      source_control_writing_style: { mode: "conventional_commits", custom_instructions: "", follow_templates: true },
    } as Record<string, JsonValue>,
    subscribers: new Map<string, Set<Subscriber>>(),
    timers: new Set<ReturnType<typeof setTimeout>>(),
    infoPatch: {} as Partial<ServerInfo>,
    modelLists: {} as Record<string, EngineModels>,
    antigravity: {
      instance_id: "antigravity",
      auth_method: "oauth-personal",
      signed_in: false,
      gcp_project: null,
      gcp_location: null,
      gemini_key_saved: false,
      vertex_key_saved: false,
      auth_flow: { phase: "idle", authorization_url: null, message: null },
      runtime: { installed: false, source: "none", version: null, path: null, managed_installed: false, managed_version: null },
    } as AntigravityStatus,

    accountMock: createAccountMock(),
    crewMock: createCrewMock(),
    crewChannelMock: null as unknown as ReturnType<typeof createCrewChannelMock>,
    codeModeMock: createCodeModeMock(),
    capacityMock: createCapacityMock(),
    oracleMock: createOracleMock(),
    escapesMock: createEscapesMock(),
    lessonsMock,
    backtestMock: createBacktestMock(),
    backgroundMock: createBackgroundMock(),
    reviewControlsMock: createReviewControlsMock(),
    flowStateMock: createFlowMock((sc, id) => boardCardState(sc, id)),
    terminalsMock: createTerminalsMock(),
    questionsMock: createQuestionsMock(),
    sessionPlans,
    stepWatches: createStepWatchesMock(),
    foldersMock: createFoldersMock(),
    keybindingsMock: createKeybindingsMock(),
    needsYouMock: createNeedsYouMock(),
    crewNotifyMock: null as unknown as ReturnType<typeof createCrewNotifyMock>,
    workflowsMock: null as unknown as ReturnType<typeof createWorkflowsMock>,
    deviceToolsMock: createDeviceToolsMock(),
    vaultMock: createVaultMock(),
    semMock: createSemMock(),
    pluginsMock: createPluginsMock(),

    // Wired below after `ctx` exists so closures see live `ctx.projects` / `ctx.threads`.
    explorerRoute: null as unknown as ReturnType<typeof createExplorerMock>,
    crewBriefMock: null as unknown as ReturnType<typeof createCrewBriefMock>,
    crewNextgenMock: createCrewNextgenMock(),
    proposalsMock: null as unknown as ReturnType<typeof createSkillProposalsMock>,
    secretsMock: null as unknown as ReturnType<typeof createSecretsMock>,
    memoryMock: createMemoryMock(),
    harnessMock: null as unknown as ReturnType<typeof createHarnessMock>,
    digestScheduleMock: createDigestScheduleMock(),
    engineHostMock: createEngineHostMock(),

    nextId(prefix: string): string {
      return `${prefix}-${++ctx.idCounter}`;
    },
    now(): string {
      return new Date(fixtures.T0 + ctx.idCounter * 1000).toISOString();
    },
    keepInstall(outcome: InstallOutcome): void {
      ctx.installs[outcome.engine] = [outcome, ...(ctx.installs[outcome.engine] ?? [])].slice(0, 20);
    },
    addKiro(permission_modes: EngineStatus["capabilities"]["permission_modes"]): void {
      const cursor = ctx.engines.find((engine) => engine.id === "cursor");
      if (!cursor) return;
      ctx.engines.push({
        ...structuredClone(cursor),
        id: "kiro",
        name: "Kiro",
        tier: "acp",
        capabilities: { ...cursor.capabilities, managed: false, approvals: false, permission_modes },
        path: "/usr/local/bin/kiro-cli",
        version: null,
        auth: "unknown",
        installer: "unknown",
        latest: null,
        support: "unknown",
        update_command: null,
        manual_hint: null,
        sign_in_command: "kiro-cli login",
        updating: false,
        problem: null,
        crew_role: "reviewer_only",
      });
    },
    append(threadId: string, runId: string | null, event: AgUiEvent): WireThreadEvent {
      const log = (ctx.logs[threadId] ??= []);
      const wire: WireThreadEvent = {
        seq: (log.at(-1)?.seq ?? 0) + 1,
        thread_id: threadId,
        run_id: runId,
        ts: new Date(fixtures.T0 + (log.length + 1) * 1000).toISOString(),
        event,
      };
      log.push(wire);
      for (const subscriber of ctx.subscribers.get(threadId) ?? []) subscriber(wire);
      return wire;
    },
    setRun(threadId: string, patch: Partial<Thread>): void {
      ctx.threads = ctx.threads.map((thread) =>
        thread.id === threadId ? { ...thread, ...patch, updated_at: ctx.now() } : thread,
      );
    },
    play(steps: (() => void)[]): void {
      let at = 0;
      const tick = () => {
        const step = steps[at];
        at += 1;
        if (!step) return;
        step();
        const timer = setTimeout(tick, ctx.stepMs);
        ctx.timers.add(timer);
      };
      const timer = setTimeout(tick, ctx.stepMs);
      ctx.timers.add(timer);
    },
    startRun(thread: Thread, prompt: string): MockResponse {
      const project = ctx.projects.find((p) => p.id === thread.project_id);
      if (project && !project.trusted) {
        return err(403, "folder_untrusted", "Trust this folder before running an engine in it.");
      }
      if (thread.active_run) return err(409, "thread_busy", "This thread already has an active run.");
      if (ctx.scenario === "cursor-thread" && thread.engine === "cursor") {
        ctx.cursorSends += 1;
        return ctx.cursorSends === 1
          ? err(409, "engine_notice_required", "Cursor does not ask before acting.")
          : err(409, "engine_mode_refused", "Cursor cannot run in Supervised mode.");
      }
      if (ctx.scenario === "unmanaged-thread" && thread.engine === "kiro") {
        return err(409, "engine_notice_required", "Orbyn cannot ask before Kiro acts.");
      }
      const runId = ctx.nextId("run");
      const run = {
        id: runId,
        thread_id: thread.id,
        state: "running" as const,
        error: null,
        started_at: ctx.now(),
        ended_at: null,
      };
      ctx.setRun(thread.id, { active_run: run, last_run_state: "running" });
      const message = ctx.nextId("m");
      const live = () => ctx.threads.find((t) => t.id === thread.id)?.active_run?.id === runId;
      const steps: (() => void)[] = fixtures
        .replyEvents(runId, thread.id, prompt, message)
        .map((event) => () => {
          if (live()) ctx.append(thread.id, runId, event);
        });
      const answer = `a-${message}`;
      steps.push(() => {
        if (live()) ctx.append(thread.id, runId, { type: "TEXT_MESSAGE_START", messageId: answer, role: "assistant" });
      });
      for (const word of fixtures.replyText.match(/\S+\s*/g) ?? []) {
        steps.push(() => {
          if (live()) ctx.append(thread.id, runId, { type: "TEXT_MESSAGE_CONTENT", messageId: answer, delta: word });
        });
      }
      steps.push(() => {
        if (!live()) return;
        ctx.append(thread.id, runId, { type: "TEXT_MESSAGE_END", messageId: answer });
        ctx.append(thread.id, runId, {
          type: "RUN_FINISHED",
          threadId: thread.id,
          runId,
          outcome: { type: "success" },
        });
        ctx.setRun(thread.id, { active_run: null, last_run_state: "completed" });
      });
      ctx.play(steps);
      return { status: 202, body: run };
    },
    decide(approval: Approval, allow: boolean): MockResponse {
      if (approval.state !== "pending") return err(409, "already_decided", `Already ${approval.state}.`);
      const decided: Approval = {
        ...approval,
        state: allow ? "allowed" : "denied",
        decided_by: "person",
        decided_at: ctx.now(),
      };
      ctx.approvals = ctx.approvals.filter((a) => a.id !== approval.id);
      ctx.append(approval.thread_id, approval.run_id, fixtures.approvalEvent(decided));
      if (!ctx.approvals.some((a) => a.thread_id === approval.thread_id)) {
        const thread = ctx.threads.find((t) => t.id === approval.thread_id);
        if (thread?.active_run) {
          const state = "running" as const;
          ctx.setRun(thread.id, { active_run: { ...thread.active_run, state }, last_run_state: state });
          const runId = thread.active_run.id;
          const id = ctx.nextId("m");
          const finish = () => {
            if (ctx.threads.find((t) => t.id === thread.id)?.active_run?.id !== runId) return;
            ctx.append(thread.id, runId, { type: "TEXT_MESSAGE_START", messageId: id, role: "assistant" });
            ctx.append(thread.id, runId, {
              type: "TEXT_MESSAGE_CONTENT",
              messageId: id,
              delta: allow ? "Approved. Finished the work." : "Denied, so I stopped there.",
            });
            ctx.append(thread.id, runId, { type: "TEXT_MESSAGE_END", messageId: id });
            ctx.append(thread.id, runId, { type: "RUN_FINISHED", threadId: thread.id, runId, outcome: { type: "success" } });
            ctx.setRun(thread.id, { active_run: null, last_run_state: "completed" });
          };
          ctx.play([finish]);
        }
      }
      return { status: 200, body: decided };
    },
    newProject(path: string, trusted = false): Project {
      const project: Project = {
        id: ctx.nextId("p"),
        name: path.split("/").at(-1)?.replace(/\.git$/, "") ?? path,
        path,
        trusted,
        is_git: true,
        managed: false,
        scratch: false,
        created_at: ctx.now(),
      };
      ctx.projects = [...ctx.projects, project];
      return project;
    },
    takeFailure(pathname: string, method?: string): MockResponse | null {
      const failure = ctx.failures.find(
        (f) => pathname.startsWith(f.path) && f.remaining > 0 && (f.method === undefined || method === undefined || f.method === method),
      );
      if (!failure) return null;
      failure.remaining -= 1;
      return err(failure.status, failure.code, failure.message, failure.detail);
    },
    pullEntries(state: string | null) {
      if (ctx.scenario === "pulls-none" || ctx.scenario === "pulls-unreachable") return [];
      if (ctx.scenario.startsWith("pulls") && state === "closed") {
        return fixtures.pullList().map((entry) => ({ ...entry, pull: { ...entry.pull, number: entry.pull.number + 1000, state: "closed" } }));
      }
      if (ctx.scenario === "pulls-resume") {
        return fixtures.pullList().map((entry) =>
          entry.pull.number === 142 ? { ...entry, pull: { ...entry.pull, number: 202, review_state: "review_required" } } : entry,
        );
      }
      if (ctx.scenario === "pulls-ready") {
        return fixtures.pullList().map((one) => (one.pull.number === 137 ? { ...one, pull: { ...one.pull, review_state: "approved" } } : one));
      }
      return ctx.scenario.startsWith("pulls") ? fixtures.pullList() : fixtures.pulls();
    },
  };

  // Wired after ctx exists so the session-view and job-log mock reads see live threads/projects.
  ctx.crewNotifyMock = createCrewNotifyMock(ctx.needsYouMock);
  ctx.workflowsMock = createWorkflowsMock(() => ctx.projects.map((project) => project.id));
  ctx.crewChannelMock = createCrewChannelMock({
    threads: () => ctx.threads,
    projects: () => ctx.projects,
    scenario: () => ctx.scenario,
    now: () => ctx.now(),
    attachments: () => ctx.uploadedAttachments,
  });
  ctx.explorerRoute = createExplorerMock(() => ctx.projects, () => ctx.threads);
  ctx.crewBriefMock = createCrewBriefMock((request, answer) => sessionPlans.assign(ctx.threads, request, answer));
  ctx.proposalsMock = createSkillProposalsMock({
    onApproved: (name, lessons) => lessonsMock.approveSkill(name, lessons),
    lessonNow: (id) => lessonsMock.lessonNow(id),
    knownRepo: (repo) => ctx.projects.some((one) => one.id === repo),
  });
  ctx.secretsMock = createSecretsMock(() => ctx.projects.map((project) => ({ id: project.id, name: project.name })));
  ctx.harnessMock = createHarnessMock({
    now: () => ctx.now(),
    onCatalogChanged: (models) => {
      ctx.modelLists["orbyn-harness"] = models;
      const harness = ctx.engines.find((engine) => engine.id === "orbyn-harness");
      if (harness) {
        const ready = models.models.length > 0;
        harness.auth = ready ? "logged_in" : "logged_out";
        harness.problem = ready ? null : fixtures.ORBYN_HARNESS_SETUP_PROBLEM;
      }
    },
  });

  return ctx;
}

export type MockContext = ReturnType<typeof createMockContext>;
