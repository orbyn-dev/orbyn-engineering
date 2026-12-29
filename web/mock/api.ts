/**
 * createMockApi: an in-memory service with the architecture's HTTP contract.
 * The dev-server plugin and the tests both drive it through `handle`.
 */
import type {
  CleanupPreview,
  CleanupReport,
  Diagnostics,
  EngineModels,
  EngineStatus,
  ServerInfo,
  UpdateStatus,
  WireThreadEvent,
  WorkspaceStatus,
} from "../src/api/types.ts";
import type { KeybindingsView } from "../src/generated/KeybindingsView.ts";
import type { ModelInfo } from "../src/generated/ModelInfo.ts";
import type { ProviderEntry } from "../src/generated/ProviderEntry.ts";
import type { RecentRequests } from "../src/generated/RecentRequests.ts";
import { resetMockContext } from "./api/reset.ts";
import { handleProviderBehaviorRoutes } from "./providers/workspaceBehavior.ts";
import { handleProviderWorkspaceStateRoutes } from "./providers/workspaceConfig.ts";
import { handleProviderExecutableRoutes } from "./providers/workspaceExecutable.ts";
import { handleEarlyRoutes } from "./api/routesEarly.ts";
import { handlePostDeleteRoutes } from "./api/routesPostDelete.ts";
import { handleSettingsRoutes } from "./api/routesSettings.ts";
import { handleWorkspaceRoutes } from "./api/routesWorkspace.ts";
import { createMockContext } from "./api/state.ts";
import { err, type MockOptions, type MockResponse, type Scenario, type Subscriber } from "./api/types.ts";
import { boardMock } from "./board.ts";
import { dashboardMock } from "./crewDashboard.ts";
import * as fixtures from "./fixtures.ts";
import { mapMock } from "./map.ts";

export type { MockOptions, MockResponse, Scenario };

export function createMockApi(options: MockOptions = {}) {
  const ctx = createMockContext(options);
  let plannerConnected = false;
  const reset = (next: Scenario = "default") => {
    plannerConnected = false;
    resetMockContext(ctx, next);
  };
  reset();

  function route(method: string, path: string, query: URLSearchParams, body: unknown): MockResponse {
    if (path === "/api/connected/planner") {
      if (method === "GET") return { status: 200, body: {
        connected: plannerConnected, created_at: plannerConnected ? "2026-12-29T05:40:00Z" : null,
      } };
      if (method === "POST") {
        plannerConnected = true;
        return { status: 200, body: { token: "orbyn_planner_EXAMPLE" } };
      }
      if (method === "DELETE") {
        plannerConnected = false;
        return { status: 204 };
      }
    }
    const seg = path.split("/").filter(Boolean).map(decodeURIComponent);
    const key = `${method} /${seg.slice(0, 2).join("/")}`;
    const data = (body ?? {}) as Record<string, unknown>;

    return (
      handleProviderWorkspaceStateRoutes(ctx, method, seg, query, data) ??
      handleProviderBehaviorRoutes(ctx, method, seg, query, data) ??
      handleProviderExecutableRoutes(ctx, method, seg, query, data) ??
      handleEarlyRoutes(ctx, method, path, seg, query, body, data) ??
      handleSettingsRoutes(ctx, key, seg, query, body, data) ??
      handleWorkspaceRoutes(ctx, key, seg, query, data) ??
      handlePostDeleteRoutes(ctx, method, seg, query, data, route) ??
      err(404, "not_found", `No mock for ${method} ${path}.`)
    );
  }

  return {
    reset,
    get scenario() {
      return ctx.scenario;
    },
    get delayMs() {
      return ctx.delayMs;
    },
    set delayMs(value: number) {
      ctx.delayMs = value;
    },
    get threads() {
      return ctx.threads;
    },
    /** Queues a failure for the next `times` requests under `path` (only those with this `method`, when one is given). */
    fail(path: string, times: number, status = 500, code = "internal", message = "Something went wrong.", method?: string, detail?: unknown) {
      ctx.failures.push({ path, remaining: times, status, code, message, method, detail });
    },
    handle(method: string, url: string, body?: unknown, confirm?: string): MockResponse {
      const parsed = new URL(url, "http://mock.local");
      if (ctx.scenario === "offline" && parsed.pathname.startsWith("/api")) {
        return err(503, "unavailable", "The service is unavailable.");
      }
      const refused = ctx.takeFailure(parsed.pathname, method);
      if (refused) return refused;
      if (
        parsed.pathname.startsWith("/api/code-runs") ||
        /^\/api\/engines\/[^/]+\/code-mode$/.test(parsed.pathname) ||
        /^\/api\/threads\/[^/]+\/code-runs$/.test(parsed.pathname)
      ) {
        const answered = ctx.codeModeMock.handle(method, parsed.pathname, body);
        if (answered) return answered;
      }
      if (parsed.pathname.startsWith("/api/account")) return ctx.accountMock.handle(method, parsed.pathname, body);
      if (parsed.pathname.startsWith("/api/settings/secrets")) return ctx.secretsMock.handle(method, parsed.pathname, body, parsed.searchParams);
      if (parsed.pathname === "/api/memory" || parsed.pathname.startsWith("/api/memory/")) {
        const answered = ctx.memoryMock.handle(method, parsed.pathname, parsed.searchParams, body);
        if (answered) return answered;
      }
      if (parsed.pathname.startsWith("/api/vault")) return ctx.vaultMock.handle(method, parsed.pathname, body, parsed.searchParams);
      if (
        parsed.pathname === "/api/plugins" ||
        parsed.pathname.startsWith("/api/plugins/") ||
        parsed.pathname === "/api/computer" ||
        parsed.pathname.startsWith("/api/computer/") ||
        parsed.pathname.startsWith("/api/voice/")
      ) {
        const answered = ctx.pluginsMock.handle(method, parsed.pathname, parsed.searchParams, body);
        if (answered) return answered;
      }
      const goalStart = /^\/api\/crew\/threads\/([^/]+)\/goal\/start$/.exec(parsed.pathname);
      if (method === "POST" && goalStart) {
        const thread = ctx.threads.find((item) => item.id === decodeURIComponent(goalStart[1] ?? ""));
        if (!thread) return err(404, "not_found", "Thread not found.");
        const prompt = body && typeof body === "object" && "prompt" in body ? String(body.prompt) : "";
        const expected = body && typeof body === "object" && "expected_goal_id" in body ? body.expected_goal_id : undefined;
        return ctx.crewChannelMock.startGoal(thread.id, prompt, () => ctx.startRun(thread, prompt), expected);
      }
      if (parsed.pathname.startsWith("/api/crew")) {
        if (ctx.scenario !== "crew" && !ctx.scenario.startsWith("crew-")) {
          const digestAnswer = ctx.digestScheduleMock.handle(method, parsed.pathname, body);
          if (digestAnswer) return digestAnswer;
        }
        const workflowAnswer = ctx.workflowsMock.handle(ctx.scenario, method, parsed.pathname, body);
        if (workflowAnswer) return workflowAnswer;
        return (
          ctx.crewNextgenMock.handle(method, parsed.pathname, body, parsed.searchParams) ??
          ctx.crewChannelMock.handle(method, parsed.pathname, body, parsed.searchParams) ??
          ctx.crewBriefMock.handle(method, parsed.pathname, body) ??
          ctx.reviewControlsMock.handle(ctx.scenario, method, parsed.pathname, body) ??
          mapMock(ctx.scenario, method, parsed.pathname, parsed.searchParams, body) ??
          boardMock(ctx.scenario, method, parsed.pathname, parsed.searchParams, (id) => ctx.needsYouMock.isDismissed("could_not_start", id), body) ??
          dashboardMock.handle(ctx.scenario, method, parsed.pathname, parsed.searchParams) ??
          ctx.flowStateMock.handle(ctx.scenario, method, parsed.pathname, parsed.searchParams, body) ??
          ctx.backgroundMock.handle(method, parsed.pathname, parsed.searchParams, body) ??
          ctx.crewNotifyMock.handle(ctx.scenario, method, parsed.pathname, body) ??
          ctx.needsYouMock.handle(ctx.scenario, method, parsed.pathname, body) ??
          ctx.escapesMock.handle(method, parsed.pathname, parsed.searchParams, body) ??
          ctx.lessonsMock.handle(method, parsed.pathname, parsed.searchParams, body) ??
          ctx.proposalsMock.handle(method, parsed.pathname, parsed.searchParams, body) ??
          ctx.backtestMock.handle(method, parsed.pathname, parsed.searchParams, body) ??
          ctx.capacityMock.handle(ctx.scenario, method, parsed.pathname, body, parsed.searchParams) ??
          ctx.oracleMock.handle(ctx.scenario, method, parsed.pathname, parsed.searchParams, body) ??
          ctx.crewMock.handle(method, parsed.pathname, body, parsed.searchParams, confirm)
        );
      }
      return route(method, parsed.pathname, parsed.searchParams, body);
    },
    terminals: ctx.terminalsMock,
    secrets: ctx.secretsMock,
    crewBrief: ctx.crewBriefMock,
    crewChannel: ctx.crewChannelMock,
    questions: ctx.questionsMock,
    folders: ctx.foldersMock,
    deviceTools: ctx.deviceToolsMock,
    codeMode: ctx.codeModeMock,
    plugins: ctx.pluginsMock,
    setCleanupPreview(preview: CleanupPreview) {
      ctx.cleanupPreviewOverride = preview;
    },
    setCleanupRun(entries: CleanupReport["entries"]) {
      ctx.cleanupRunEntries = entries;
    },
    setKeybindings(view: KeybindingsView) {
      ctx.keybindingsMock.set(view);
    },
    setAccountWaiting(count: number) {
      ctx.accountMock.setWaiting(count);
    },
    setAccount(knobs: Parameters<typeof ctx.accountMock.setKnobs>[0]) {
      ctx.accountMock.setKnobs(knobs);
    },
    events(threadId: string, after: number): WireThreadEvent[] {
      return (ctx.logs[threadId] ?? []).filter((event) => event.seq > after);
    },
    subscribe(threadId: string, subscriber: Subscriber): () => void {
      const set = ctx.subscribers.get(threadId) ?? new Set<Subscriber>();
      ctx.subscribers.set(threadId, set);
      set.add(subscriber);
      return () => set.delete(subscriber);
    },
    failSetup() {
      ctx.failNextSetup = true;
    },
    failClone(message = "fatal: repository 'bad url with spaces' does not exist") {
      ctx.cloneError = message;
    },
    failUpdateStep(id: string) {
      ctx.failStep = id;
    },
    patchInfo(patch: Partial<ServerInfo>) {
      ctx.infoPatch = { ...ctx.infoPatch, ...patch };
    },
    setEngineModels(engine: string, models: EngineModels | ModelInfo[]) {
      const listing: EngineModels = Array.isArray(models) ? { ...fixtures.engineModels(engine), models: structuredClone(models) } : models;
      ctx.modelLists = { ...ctx.modelLists, [engine]: listing };
    },
    patchUpdates(patch: Partial<UpdateStatus>) {
      ctx.updates = { ...ctx.updates, ...patch };
    },
    setBrowserProfiles(rows: { id: string; name: string; in_use: boolean }[]) {
      ctx.browserProfiles = rows;
    },
    patchDiagnostics(patch: Partial<Diagnostics>) {
      ctx.diagnosticsPatch = { ...ctx.diagnosticsPatch, ...patch };
    },
    setRecentRequests(requests: RecentRequests) {
      ctx.recentRequests = requests;
    },
    setFoundPrograms(entries: ProviderEntry[]) {
      ctx.foundPrograms = entries;
    },
    setNativeSessionCount(engine: string, count: number, truncated = false) {
      ctx.nativeCounts.set(engine, { count, truncated });
    },
    groupProjects(ids: string[]) {
      ctx.groupedProjects = ids;
    },
    setEngines(next: EngineStatus[]) {
      ctx.engines = structuredClone(next);
    },
    patchWorkspace(patch: Partial<WorkspaceStatus>) {
      ctx.managed = { ...ctx.managed, ...patch };
    },
    get workspace() {
      return ctx.managed;
    },
    get updates() {
      return ctx.updates;
    },
  };
}

export type MockApi = ReturnType<typeof createMockApi>;
