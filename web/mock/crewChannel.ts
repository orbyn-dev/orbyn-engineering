import { createDirectMessages } from "./crew/directMessages.ts";
import { createCrewSessionMock } from "./crew/sessionView.ts";
import { capabilityForProvider, type UploadedAttachment } from "./crew/directAttachments.ts";
import { invoiceGoal } from "./crewGoal.ts";
import type { CrewBotConfig } from "../src/generated/CrewBotConfig.ts";
import type { SelectionRecord } from "../src/generated/SelectionRecord.ts";
import { mirroredLegacyFields, mockSelectionError, resolveMockSelection } from "./crew/selection.ts";
import type { CrewGlobalSettings } from "../src/generated/CrewGlobalSettings.ts";
import type { DelegatedBotSummary } from "../src/generated/DelegatedBotSummary.ts";
import type { Project } from "../src/generated/Project.ts";
import type { ProjectCrewProfile } from "../src/generated/ProjectCrewProfile.ts";
import type { SetupProbeProposal } from "../src/generated/SetupProbeProposal.ts";
import type { ThreadBotsResponse } from "../src/generated/ThreadBotsResponse.ts";
import type { ThreadChannelEvent } from "../src/generated/ThreadChannelEvent.ts";
import type { ThreadChannelState } from "../src/generated/ThreadChannelState.ts";
import type { ThreadPostDecision } from "../src/generated/ThreadPostDecision.ts";
import type { Thread } from "../src/generated/Thread.ts";
import type { ThreadPostRequest } from "../src/generated/ThreadPostRequest.ts";
import type { ThreadRouteTarget } from "../src/generated/ThreadRouteTarget.ts";

interface MockResponse {
  status: number;
  body?: unknown;
}
const DEFAULT_ROSTER: CrewBotConfig[] = [
  {
    id: "chief",
    name: "Chief of Staff",
    role: "architect",
    face_shape: "diamond",
    face_color: "amber",
    provider: "claude",
    model: "default",
    effort: "medium",
    worktree_isolated: false,
    enabled: true,
  },
  {
    id: "build",
    name: "Builder",
    role: "builder",
    face_shape: "hex",
    face_color: "blue",
    provider: "codex",
    model: "default",
    effort: "high",
    worktree_isolated: true,
    enabled: true,
  },
  {
    id: "review",
    name: "Reviewer",
    role: "reviewer",
    face_shape: "arch",
    face_color: "emerald",
    provider: "claude",
    model: "default",
    effort: "high",
    worktree_isolated: false,
    enabled: true,
  },
  {
    id: "research",
    name: "Researcher",
    role: "researcher",
    face_shape: "circle",
    face_color: "violet",
    provider: "opencode",
    model: "default",
    effort: "default",
    worktree_isolated: false,
    enabled: true,
  },
];

function defaultGlobalSettings(): CrewGlobalSettings {
  return {
    default_thread_mode: "team",
    auto_setup_new_projects: true,
    bot_animations: "reduced",
    default_roster: structuredClone(DEFAULT_ROSTER),
    max_parallel_bots: 3,
    turn_budget: 40,
    cleanup_worktrees: true,
  };
}

function defaultProjectProfile(projectId: string, settings: CrewGlobalSettings): ProjectCrewProfile {
  return {
    project_id: projectId,
    state: "unconfigured",
    stale_reasons: [],
    default_thread_mode: null,
    work_mode: "isolated",
    roster: structuredClone(settings.default_roster),
    max_parallel_bots: settings.max_parallel_bots,
    turn_budget: settings.turn_budget,
    chief_wake_ceiling: 20,
    execution_policy: { version: 1, mode: "continuous" },
    cleanup_worktrees: settings.cleanup_worktrees,
    max_depth: 1,
    checks: ["npm test", "cargo test"],
    detected_stack: ["TypeScript", "Rust"],
    updated_at: new Date().toISOString(),
  };
}

function defaultThreadBots(threadId: string): ThreadBotsResponse {
  const bots: DelegatedBotSummary[] = [
    {
      thread_id: threadId,
      bot_id: "chief",
      bot_name: "Chief of Staff",
      role: "architect",
      face_shape: "diamond",
      face_color: "amber",
      state: "acquiring",
      status_label: "Thinking",
      active_task_id: null,
      queue_depth: 0,
    },
    {
      thread_id: threadId,
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      face_shape: "hex",
      face_color: "blue",
      state: "executing",
      status_label: "Building app",
      active_task_id: "task-build-1",
      queue_depth: 1,
    },
    {
      thread_id: threadId,
      bot_id: "review",
      bot_name: "Reviewer",
      role: "reviewer",
      face_shape: "arch",
      face_color: "emerald",
      state: "queued",
      status_label: "Queued",
      active_task_id: "task-review-1",
      queue_depth: 1,
    },
  ];
  return { thread_id: threadId, state: "dispatched", bots };
}

type ChannelListener = (event: ThreadChannelEvent) => void;

export interface CrewChannelMockOptions {
  /** Live integration state for the QA session-view and job-log mock reads. */
  threads?: () => readonly Thread[];
  projects?: () => readonly Project[];
  scenario?: () => string;
  now?: () => string;
  attachments?: () => readonly UploadedAttachment[];
}

export function createCrewChannelMock(options: CrewChannelMockOptions = {}) {
  let settings = defaultGlobalSettings();
  const sessionMock = createCrewSessionMock();
  const profiles = new Map<string, ProjectCrewProfile>();
  /** Saved v2 records by scope: "global|<bot>" or "project|<project_id>|<bot>". */
  const selectionRecords = new Map<string, SelectionRecord>();
  const threads = new Map<string, ThreadBotsResponse>();
  const listeners = new Map<string, Set<ChannelListener>>();

  const getProfile = (projectId: string): ProjectCrewProfile => {
    const existing = profiles.get(projectId);
    if (existing) return existing;
    const created = defaultProjectProfile(projectId, settings);
    profiles.set(projectId, created);
    return created;
  };
  const getThread = (threadId: string): ThreadBotsResponse => {
    const existing = threads.get(threadId);
    if (existing) return existing;
    const created = defaultThreadBots(threadId);
    const scenario = options.scenario?.();
    if (scenario === "crew-g11-complete" || scenario === "crew-g11-none") created.bots = [];
    if (scenario === "crew-continuity" && threadId === "t-tools-live") created.bots.filter((bot) => bot.bot_id !== "chief").forEach((bot) => { bot.last_summary = "Stopped"; });
    if (scenario === "crew-g11-waiting") created.bots = created.bots.filter((bot) => bot.bot_id === "review");
    threads.set(threadId, created);
    return created;
  };

  const emit = (threadId: string, state: ThreadChannelState, bots: DelegatedBotSummary[]) => {
    const event: ThreadChannelEvent = {
      thread_id: threadId,
      state,
      bots: structuredClone(bots),
      timestamp: new Date().toISOString(),
    };
    const set = listeners.get(threadId);
    if (!set) return;
    for (const listener of set) listener(event);
  };

  const directMessages = createDirectMessages({
    getThread,
    saveThread: (threadId, page) => {
      threads.set(threadId, page);
      emit(threadId, page.state, page.bots);
    },
    getProfile,
    getSettings: () => settings,
    getAttachments: () => options.attachments?.() ?? [],
    capabilityFor: (botId, projectId) => {
      const roster = [...getProfile(projectId).roster, ...settings.default_roster];
      const config = roster.find((bot) => bot.id.toLowerCase() === botId.toLowerCase());
      return capabilityForProvider(config?.provider ?? (botId.toLowerCase() === "build" ? "codex" : undefined));
    },
  });
  return {
    seedFailedStart(code = false) { (code ? directMessages.seedFailedStartCode : directMessages.seedFailedStart)(); },
    seedExplainBot() { const b = getThread("t-approval").bots.find((x) => x.bot_id === "build"); if (b) b.worker_thread_id = "w-build"; },
    reset(withGoal = false, withNeedsChoice = false, withPlanRestore = false) {
      sessionMock.reset();
      settings = defaultGlobalSettings();
      profiles.clear();
      threads.clear();
      directMessages.reset();
      selectionRecords.clear();
      if (withGoal) {
        getProfile("p-app").state = "ready";
        const t = getThread("t-done");
        t.goal = invoiceGoal();
        if (withPlanRestore) t.bots = t.bots.map((bot) => bot.bot_id === "build" ? { ...bot, active_task_id: "trace-replay-1", worker_thread_id: "w-trace-replay-1" } : bot);
      }
      if (withNeedsChoice) {
        const profile = defaultProjectProfile("p-app", settings);
        profile.state = "ready";
        profile.roster = profile.roster.map((bot) =>
          bot.id === "chief"
            ? { ...bot, provider: "claude", model: "sonnet-4.6", effort: "xhigh" }
            : bot,
        );
        profiles.set("p-app", profile);
      }
    },

    startGoal(threadId: string, prompt: string, run: () => MockResponse, expected?: unknown): MockResponse {
      const current = getThread(threadId);
      if (expected !== undefined && (!current.goal || current.goal.id !== expected || !["plan_failed", "exhausted"].includes(current.goal.state))) {
        return { status: 409, body: { code: "invalid_input", message: "This goal has changed. Check the latest result." } };
      }
      if (current.goal && ["active", "paused", "planning"].includes(current.goal.state)) {
        return { status: 409, body: { code: "thread_busy", message: "Finish or stop this goal first." } };
      }
      const match = /^Run as a Crew goal\nObjective: (.+)\nAcceptance: (.+)\nDelivery: (patch|pr|merge)$/.exec(prompt);
      if (!match) return { status: 400, body: { code: "invalid_input", message: "Check the goal fields." } };
      const result = run();
      if (result.status >= 400) return result;
      const [, objective = "", acceptance = "", delivery = "patch"] = match;
      const stamp = new Date().toISOString();
      const steps = [
        { id: "work", title: objective, kind: "work", depends_on: [] as string[] },
        { id: "checks", title: acceptance, kind: "check", depends_on: ["work"] },
        { id: "review", title: "Review changes", kind: "review", depends_on: ["work"] },
      ];
      if (delivery !== "patch") steps.push({ id: "deliver", title: "Deliver changes", kind: "delivery", depends_on: ["checks", "review"] });
      current.goal = {
        baseline_head: "a".repeat(40), checks: [],
        id: "goal-" + stamp, state: "active", created_at: stamp, updated_at: stamp,
        plan: { objective, acceptance, delivery, steps }, attempts: [],
      };
      emit(threadId, current.state, current.bots);
      return result;
    },

    seedInvoice(ids: string[], withAssignments = true) {
      if (withAssignments) {
        // QA direct-message fixture: the seeded invoice workers dates/fixture are thread bots
        // (not in the default roster), so make p-app ready and name both in its roster. Sends to
        // roster bots keep their ordinary behaviour.
        const profile = getProfile("p-app");
        profile.state = "ready";
        for (const botId of ["dates", "fixture"]) {
          if (profile.roster.some((bot) => bot.id === botId)) continue;
          profile.roster.push({
            id: botId, name: "Reviewer", role: "reviewer", face_shape: "arch", face_color: "emerald",
            provider: "claude", model: "default", effort: "medium", worktree_isolated: false, enabled: true,
          });
        }
      }
      for (const thread_id of ids) {
        const bots: DelegatedBotSummary[] = withAssignments && thread_id === "t-done" ? ["dates", "fixture"].map((id): DelegatedBotSummary => ({
          thread_id, bot_id: id, bot_name: "Reviewer", role: "reviewer", face_shape: "arch", face_color: "emerald",
          state: "dormant", queue_depth: 0, active_task_id: "task-invoice", worker_thread_id: `t-invoice-${id}`,
          ...(id === "dates" ? { status_label: "Done", last_summary: "Reviewed date validation." }
            : { status_label: "Failed", last_error: "CSV fixture mismatch." }),
        })) : [];
        threads.set(thread_id, { thread_id, state: "idle", bots });
      }
    },

    snapshot(threadId: string): ThreadChannelEvent {
      const current = getThread(threadId);
      return {
        thread_id: threadId,
        state: current.state,
        bots: structuredClone(current.bots),
        timestamp: new Date().toISOString(),
      };
    },

    subscribe(threadId: string, listener: ChannelListener): () => void {
      let set = listeners.get(threadId);
      if (!set) {
        set = new Set();
        listeners.set(threadId, set);
      }
      set.add(listener);
      return () => {
        set?.delete(listener);
      };
    },

    handle(method: string, path: string, body?: unknown, searchParams?: URLSearchParams): MockResponse | null {
      const capabilityMatch = /^\/api\/crew\/threads\/([^/]+)\/bots\/([^/]+)\/attachments$/.exec(path);
      if (capabilityMatch && method === "GET") {
        const threadId = decodeURIComponent(capabilityMatch[1] ?? "");
        const botId = decodeURIComponent(capabilityMatch[2] ?? "");
        const thread = options.threads?.().find((entry) => entry.id === threadId);
        if (!thread) return { status: 404, body: { code: "not_found", message: "Thread not found." } };
        const roster = [...getProfile(thread.project_id).roster, ...settings.default_roster];
        const config = roster.find((bot) => bot.id.toLowerCase() === botId.toLowerCase());
        const known = config !== undefined || getThread(threadId).bots.some((bot) => bot.bot_id.toLowerCase() === botId.toLowerCase());
        if (!known) return { status: 404, body: { code: "not_found", message: "Bot not found." } };
        const provider = config?.provider ?? (botId.toLowerCase() === "build" ? "codex" : undefined);
        return { status: 200, body: capabilityForProvider(provider) };
      }
      const sessionView = sessionMock.handle(method, path, body, searchParams ?? new URLSearchParams(), {
        scenario: options.scenario?.() ?? "default",
        threads: options.threads?.() ?? [],
        projects: options.projects?.() ?? [],
        botsFor: (threadId) => getThread(threadId).bots,
        now: options.now?.() ?? new Date().toISOString(),
      });
      if (sessionView) return sessionView;
      const direct = directMessages.handle(method, path, body);
      if (direct) return direct;
      if (path === "/api/crew/settings") {
        if (method === "GET") return { status: 200, body: structuredClone(settings) };
        if (method === "PUT" && body && typeof body === "object") {
          settings = structuredClone(body as CrewGlobalSettings);
          const keep = new Set(settings.default_roster.map((bot) => bot.id));
          for (const key of [...selectionRecords.keys()]) {
            if (key.startsWith("global|") && !keep.has(key.slice("global|".length))) selectionRecords.delete(key);
          }
          return { status: 200, body: structuredClone(settings) };
        }
      }

      const projectMatch = /^\/api\/crew\/projects\/([^/]+)\/profile(\/probe)?$/.exec(path);
      if (projectMatch) {
        const projectId = decodeURIComponent(projectMatch[1] ?? "");
        const isProbe = Boolean(projectMatch[2]);
        if (isProbe && method === "POST") {
          const base = getProfile(projectId);
          const proposed: ProjectCrewProfile = {
            ...structuredClone(base),
            state: "proposed",
            updated_at: new Date().toISOString(),
          };
          profiles.set(projectId, proposed);
          const proposal: SetupProbeProposal = {
            profile: structuredClone(proposed),
            available_providers: ["claude", "codex", "opencode"],
            detected_stack: ["TypeScript", "Rust"],
            detected_checks: ["npm test", "cargo test"],
            warnings: [],
          };
          return { status: 200, body: proposal };
        }
        if (!isProbe && method === "GET") {
          return { status: 200, body: structuredClone(getProfile(projectId)) };
        }
        if (!isProbe && method === "PUT" && body && typeof body === "object") {
          const next = {
            ...(body as ProjectCrewProfile),
            project_id: projectId,
            max_depth: 1,
            updated_at: new Date().toISOString(),
          };
          profiles.set(projectId, structuredClone(next));
          const prefix = `project|${projectId}|`;
          const keep = new Set(next.roster.map((bot) => bot.id));
          for (const key of [...selectionRecords.keys()]) {
            if (key.startsWith(prefix) && !keep.has(key.slice(prefix.length))) selectionRecords.delete(key);
          }
          return { status: 200, body: structuredClone(next) };
        }
        if (!isProbe && method === "DELETE") {
          profiles.delete(projectId);
          const prefix = `project|${projectId}|`;
          for (const key of [...selectionRecords.keys()]) {
            if (key.startsWith(prefix)) selectionRecords.delete(key);
          }
          return { status: 200, body: structuredClone(defaultProjectProfile(projectId, settings)) };
        }
      }

      const globalSelectionMatch = /^\/api\/crew\/settings\/default-roster\/bots\/([^/]+)\/selection$/.exec(path);
      if (globalSelectionMatch) {
        const botId = decodeURIComponent(globalSelectionMatch[1] ?? "");
        const key = `global|${botId}`;
        const bot = settings.default_roster.find((candidate) => candidate.id === botId);
        if (!bot) return { status: 404, body: { code: "not_found", message: `No Crew bot '${botId}'.` } };
        if (method === "GET") return { status: 200, body: structuredClone(resolveMockSelection(bot, selectionRecords.get(key))) };
        if (method === "DELETE") {
          selectionRecords.delete(key);
          return { status: 200, body: structuredClone(resolveMockSelection(bot, undefined)) };
        }
        if (method === "PUT" && body && typeof body === "object") {
          const selection = (body as { selection?: SelectionRecord }).selection;
          const refusal = mockSelectionError(selection, bot);
          if (refusal || !selection) return refusal ?? { status: 400, body: { code: "invalid_input" } };
          selectionRecords.set(key, structuredClone(selection));
          const mirrored = mirroredLegacyFields(bot, selection);
          settings = {
            ...settings,
            default_roster: settings.default_roster.map((candidate) => (candidate.id === botId ? mirrored : candidate)),
          };
          return { status: 200, body: structuredClone(resolveMockSelection(mirrored, selectionRecords.get(key))) };
        }
      }

      const projectSelectionMatch = /^\/api\/crew\/projects\/([^/]+)\/bots\/([^/]+)\/selection$/.exec(path);
      if (projectSelectionMatch) {
        const projectId = decodeURIComponent(projectSelectionMatch[1] ?? "");
        const botId = decodeURIComponent(projectSelectionMatch[2] ?? "");
        const key = `project|${projectId}|${botId}`;
        const profile = getProfile(projectId);
        const bot = profile.roster.find((candidate) => candidate.id === botId);
        if (!bot) return { status: 404, body: { code: "not_found", message: `No Crew bot '${botId}'.` } };
        if (method === "GET") return { status: 200, body: structuredClone(resolveMockSelection(bot, selectionRecords.get(key))) };
        if (method === "DELETE") {
          selectionRecords.delete(key);
          return { status: 200, body: structuredClone(resolveMockSelection(bot, undefined)) };
        }
        if (method === "PUT" && body && typeof body === "object") {
          const selection = (body as { selection?: SelectionRecord }).selection;
          const refusal = mockSelectionError(selection, bot);
          if (refusal || !selection) return refusal ?? { status: 400, body: { code: "invalid_input" } };
          selectionRecords.set(key, structuredClone(selection));
          const mirrored = mirroredLegacyFields(bot, selection);
          profiles.set(projectId, {
            ...profile,
            roster: profile.roster.map((candidate) => (candidate.id === botId ? mirrored : candidate)),
            updated_at: new Date().toISOString(),
          });
          return { status: 200, body: structuredClone(resolveMockSelection(mirrored, selectionRecords.get(key))) };
        }
      }

      if (method === "GET" && path === "/api/crew/threads/bot-summary") {
        let ids: unknown;
        try {
          ids = JSON.parse(searchParams?.get("ids") ?? "null");
        } catch {
          return { status: 400, body: { message: "Invalid thread IDs" } };
        }
        if (!Array.isArray(ids) || !ids.length || ids.length > 12 || !ids.every(id => typeof id === "string" && id.trim())) {
          return { status: 400, body: { message: "Expected 1 to 12 thread IDs" } };
        }
        const body = ids.map(id => {
          const { thread_id, state, bots } = getThread(id);
          return { thread_id, state, bots, timestamp: new Date().toISOString() };
        });
        return { status: 200, body: structuredClone(body) };
      }

      const botsMatch = /^\/api\/crew\/threads\/([^/]+)\/bots$/.exec(path);
      if (botsMatch && method === "GET") {
        const threadId = decodeURIComponent(botsMatch[1] ?? "");
        return { status: 200, body: structuredClone(getThread(threadId)) };
      }

      const goalMatch = /^\/api\/crew\/threads\/([^/]+)\/goal$/.exec(path);
      if (goalMatch && method === "POST") {
        const threadId = decodeURIComponent(goalMatch[1] ?? "");
        const current = getThread(threadId);
        const goal = current.goal;
        const input = body as { goal_id?: string; action?: string } | undefined;
        const allowed = goal?.state === "active" ? ["pause", "stop"]
          : goal?.state === "paused" ? ["resume", "stop"]
          : goal?.state === "planning" ? ["stop"] : [];
        if (!goal || input?.goal_id !== goal.id || !allowed.includes(input.action ?? "")) {
          return { status: 409, body: { code: "invalid_input", message: "That goal is no longer available." } };
        }
        goal.state = input.action === "pause" ? "paused" : input.action === "resume" ? "active" : "stopped";
        goal.updated_at = new Date().toISOString();
        if (goal.state === "stopped") {
          for (const attempt of goal.attempts) {
            if (attempt.state !== "running" && attempt.state !== "queued") continue;
            attempt.state = "cancelled";
            attempt.ended_at = goal.updated_at;
          }
        }
        emit(threadId, current.state, current.bots);
        return { status: 200, body: structuredClone(goal) };
      }

      const stopBotMatch = /^\/api\/crew\/threads\/([^/]+)\/bots\/([^/]+)\/stop$/.exec(path);
      if (stopBotMatch && method === "POST") {
        const threadId = decodeURIComponent(stopBotMatch[1] ?? "");
        const botId = decodeURIComponent(stopBotMatch[2] ?? "");
        const current = getThread(threadId);
        const nextBots = current.bots.map((bot) =>
          bot.bot_id.toLowerCase() === botId.toLowerCase()
            ? {
                ...bot,
                state: bot.state === "executing" || bot.state === "acquiring" || bot.state === "compacting"
                  ? ("paused" as const)
                  : ("dormant" as const),
                status_label: "Stopped",
                queue_depth: bot.state === "queued" ? 0 : bot.queue_depth,
                active_tool_calls: [],
              }
            : bot,
        );
        const updated: ThreadBotsResponse = {
          thread_id: threadId,
          state: current.state,
          bots: nextBots,
        };
        threads.set(threadId, updated);
        emit(threadId, updated.state, updated.bots);
        return { status: 200, body: structuredClone(updated) };
      }

      const stopAllMatch = /^\/api\/crew\/threads\/([^/]+)\/stop-all$/.exec(path);
      if (stopAllMatch && method === "POST") {
        const threadId = decodeURIComponent(stopAllMatch[1] ?? "");
        const current = getThread(threadId);
        const nextBots = current.bots.map((bot) => ({
          ...bot,
          state: "dormant" as const,
          status_label: "Idle",
          active_task_id: null,
          queue_depth: 0,
          owned_paths: [],
          active_tool_calls: [],
        }));
        const updated: ThreadBotsResponse = {
          thread_id: threadId,
          state: "idle",
          bots: nextBots,
        };
        threads.set(threadId, updated);
        emit(threadId, updated.state, updated.bots);
        return { status: 200, body: structuredClone(updated) };
      }

      const postMatch = /^\/api\/crew\/threads\/([^/]+)\/channel\/post$/.exec(path);
      if (postMatch && method === "POST" && body && typeof body === "object") {
        const threadId = decodeURIComponent(postMatch[1] ?? "");
        const req = body as ThreadPostRequest;
        directMessages.rememberThreadProject(threadId, req.project_id);
        const profile = getProfile(req.project_id);
        const current = getThread(threadId);
        const mode = req.mode ?? profile.default_thread_mode ?? settings.default_thread_mode;

        if (mode === "team" && !req.run_solo_once && profile.state !== "ready") {
          const decision: ThreadPostDecision = {
            thread_id: threadId,
            state: "setup_gate",
            target: { kind: "setup_gate" },
            llm_routing_calls: 0,
            stale_reasons: [...profile.stale_reasons],
            delegated_bots: structuredClone(current.bots),
          };
          return { status: 200, body: decision };
        }

        const lower = req.text.toLowerCase();
        const enabledBots = profile.roster.filter((bot) => bot.enabled);
        let target: ThreadRouteTarget = { kind: "cos_direct" };
        let nextState: ThreadChannelState = "cos_direct";

        if (/@everyone\b/.test(lower)) {
          const ids = enabledBots.filter((b) => b.id !== "chief").map((b) => b.id);
          target = { kind: "everyone", bot_ids: ids };
          nextState = "dispatched";
        } else {
          const matched = enabledBots.filter((b) =>
            lower.includes(`@${b.name.toLowerCase()}`) || lower.includes(`@${b.id.toLowerCase()}`),
          );
          if (matched.length === 1) {
            target = { kind: "direct_bot", bot_id: matched[0]!.id };
            nextState = "dispatched";
          } else if (matched.length > 1) {
            target = { kind: "direct_bots", bot_ids: matched.map((b) => b.id) };
            nextState = "dispatched";
          }
        }

        current.state = nextState;
        emit(threadId, current.state, current.bots);
        const decision: ThreadPostDecision = {
          thread_id: threadId,
          state: nextState,
          target,
          llm_routing_calls: 0,
          stale_reasons: [],
          delegated_bots: structuredClone(current.bots),
        };
        return { status: 200, body: decision };
      }

      return null;
    },
  };
}
