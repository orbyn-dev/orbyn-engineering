import { vi } from "vitest";
import type { AgentUsagePage, EngineLimits, EngineStatus, LimitsOverview, UsageReport, UsageRequestPage, UsageScanProgress, UsageSessionPage } from "../../../api/types";
import type { OrgBillingConnectRequest } from "../../../generated/OrgBillingConnectRequest";
import type { OrgBillingConnection } from "../../../generated/OrgBillingConnection";
import type { OrgBillingDisconnectResponse } from "../../../generated/OrgBillingDisconnectResponse";
import type { OrgBillingOverview } from "../../../generated/OrgBillingOverview";
import type { OrgBillingReconciliationReport } from "../../../generated/OrgBillingReconciliationReport";

export type MaybePromise<T> = T | Promise<T>;
export type HandlerResult<T> = MaybePromise<T | Response>;

export interface UsageRequest { days: number; device?: string; signal?: AbortSignal }
export interface LimitsRequest { force: boolean; signal?: AbortSignal }
export interface UsageRequestsRequest { days: number; before?: number; signal?: AbortSignal }
export interface UsageSessionsRequest { days?: number; thread?: string; signal?: AbortSignal }
export interface UsageAgentsRequest { days?: number; engine?: string; signal?: AbortSignal }
export interface EngineLimitsRequest { engine: string; force: boolean; signal?: AbortSignal }
export interface DeferredResponse<T> {
  promise: Promise<Response>;
  resolve: (value: T, status?: number) => void;
  fail: (code: string, message: string, status?: number) => void;
}

export function jsonResponse(body: unknown, status = 200): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

export const apiError = (code: string, message: string, status = 500): Response => jsonResponse({ code, message }, status);

export function deferredResponse<T>(): DeferredResponse<T> {
  let done!: (res: Response) => void;
  const promise = new Promise<Response>((resolve) => { done = resolve; });
  return {
    promise,
    resolve: (value, status = 200) => done(jsonResponse(value, status)),
    fail: (code, message, status = 500) => done(apiError(code, message, status)),
  };
}

export function report(tokens: number, model = "local-model"): UsageReport {
  return {
    host_id: "local",
    scanned_at: "2026-11-05T00:00:00Z",
    engines: [{
      engine: "claude", status: "scanned", files_scanned: 1, files_skipped: 0, history_path: null,
      models: [{
        model, input_tokens: tokens, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
        estimated_cost: null, cost_split: null,
        tiers: [{ tier: "standard", tokens, estimated_cost: null }], unpriced_tokens: tokens, days: [],
      }],
      days: [],
    }],
  };
}

const DEFAULT_CAPABILITIES: EngineStatus["capabilities"] = {
  streaming: true,
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  managed: true,
  skill_delivery: [],
  goal_control: false,
  decline_feedback: false,
  permission_modes: [],
  background_tasks: false,
  stop_task: false,
  steer: false,
  fork: false,
  revert: false,
};

export const engine = (id: string, name: string, over: Partial<EngineStatus> = {}): EngineStatus => ({
  id,
  name,
  tier: "native",
  capabilities: DEFAULT_CAPABILITIES,
  installed: true,
  path: null,
  version: null,
  auth: "logged_in",
  installer: "unknown",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
  ...over,
});

export const codexWindow = (
  over: Partial<EngineLimits["windows"][number]> = {},
): EngineLimits["windows"][number] => ({
  id: "primary",
  label: "5 hours",
  used_percent: 85,
  window_minutes: 300,
  resets_at: null,
  ...over,
});

export const limitsOf = (
  engines: LimitsOverview["engines"],
  unavailable: LimitsOverview["unavailable"] = [],
): LimitsOverview => ({ pooled: [], engines, unavailable });

export const codexLimits = (usedPercent = 37) =>
  limitsOf([{ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: usedPercent })] }]);

function raceAbort(promise: Promise<Response>, signal?: AbortSignal | null): Promise<Response> {
  if (!signal) return promise;
  if (signal.aborted) return Promise.reject(new DOMException("Aborted", "AbortError"));
  return new Promise<Response>((resolve, reject) => {
    const onAbort = () => reject(new DOMException("Aborted", "AbortError"));
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (res) => { signal.removeEventListener("abort", onAbort); resolve(res); },
      (err) => { signal.removeEventListener("abort", onAbort); reject(err); },
    );
  });
}

async function toResponse<T>(result: HandlerResult<T>): Promise<Response> {
  const resolved = await result;
  return resolved instanceof Response ? resolved : jsonResponse(resolved);
}

export class FakeUsageServer {
  readonly usageCalls: UsageRequest[] = [];
  readonly refreshCalls: UsageRequest[] = [];
  readonly limitsCalls: LimitsRequest[] = [];
  readonly requestCalls: UsageRequestsRequest[] = [];
  readonly sessionCalls: UsageSessionsRequest[] = [];
  readonly agentCalls: UsageAgentsRequest[] = [];
  readonly engineLimitsCalls: EngineLimitsRequest[] = [];
  readonly orgBillingCalls: Array<{ signal?: AbortSignal }> = [];
  readonly orgConnectCalls: Array<{ provider: string; body: OrgBillingConnectRequest }> = [];
  readonly orgDisconnectCalls: string[] = [];
  readonly orgReconcileCalls: Array<{ provider: string; signal?: AbortSignal }> = [];
  enginesCalls = 0;

  private usageQueue: Array<HandlerResult<UsageReport>> = [];
  private usageHandler: (req: UsageRequest) => HandlerResult<UsageReport> = () => report(101);
  private refreshQueue: Array<HandlerResult<UsageReport>> = [];
  private refreshHandler: (req: UsageRequest) => HandlerResult<UsageReport> = () => report(101);
  private limitsQueue: Array<HandlerResult<LimitsOverview>> = [];
  private limitsHandler: (req: LimitsRequest) => HandlerResult<LimitsOverview> = () => limitsOf([]);
  private engineLimitsHandler: (req: EngineLimitsRequest) => HandlerResult<EngineLimits> = () =>
    apiError("unavailable", "Engine limits unavailable.", 503);
  private enginesData: EngineStatus[] = [];
  private scanData: UsageScanProgress = { running: false, engines: [] };
  private requestsHandler: (req: UsageRequestsRequest) => HandlerResult<UsageRequestPage> = () => ({
    requests: [],
    total: 0,
    next_before: null,
    coverage: [],
  });
  private sessionsHandler: (req: UsageSessionsRequest) => HandlerResult<UsageSessionPage> = () => ({
    sessions: [],
    coverage: [],
  });
  private agentsHandler: (req: UsageAgentsRequest) => HandlerResult<AgentUsagePage> = () => ({
    agents: [],
    coverage: [],
  });
  private orgBillingHandler: () => HandlerResult<OrgBillingOverview> = () => ({ connections: [], providers: [] });
  private orgConnectHandler: (provider: string, body: OrgBillingConnectRequest) => HandlerResult<OrgBillingConnection> = (provider) => ({ provider, status: "connected" });
  private orgDisconnectHandler: (provider: string) => HandlerResult<OrgBillingDisconnectResponse> = (provider) => ({ provider, disconnected: true });
  private orgReconcileHandler: (provider: string) => HandlerResult<OrgBillingReconciliationReport> = (provider) =>
    apiError("not_connected", `Organization billing is not connected for ${provider}.`, 404);

  setUsage(data: HandlerResult<UsageReport>): this { this.usageHandler = () => data; return this; }
  onUsage(handler: (req: UsageRequest) => HandlerResult<UsageReport>): this { this.usageHandler = handler; return this; }
  queueUsage(...items: Array<HandlerResult<UsageReport>>): this { this.usageQueue.push(...items); return this; }
  setRefresh(data: HandlerResult<UsageReport>): this { this.refreshHandler = () => data; return this; }
  queueRefresh(...items: Array<HandlerResult<UsageReport>>): this { this.refreshQueue.push(...items); return this; }
  setLimits(data: HandlerResult<LimitsOverview>): this { this.limitsHandler = () => data; return this; }
  queueLimits(...items: Array<HandlerResult<LimitsOverview>>): this { this.limitsQueue.push(...items); return this; }
  onEngineLimits(handler: (req: EngineLimitsRequest) => HandlerResult<EngineLimits>): this { this.engineLimitsHandler = handler; return this; }
  setEngines(engines: EngineStatus[]): this { this.enginesData = engines; return this; }
  setRequests(data: HandlerResult<UsageRequestPage>): this { this.requestsHandler = () => data; return this; }
  onRequests(handler: (req: UsageRequestsRequest) => HandlerResult<UsageRequestPage>): this { this.requestsHandler = handler; return this; }
  setSessions(data: HandlerResult<UsageSessionPage>): this { this.sessionsHandler = () => data; return this; }
  onSessions(handler: (req: UsageSessionsRequest) => HandlerResult<UsageSessionPage>): this { this.sessionsHandler = handler; return this; }
  setAgents(data: HandlerResult<AgentUsagePage>): this { this.agentsHandler = () => data; return this; }
  onAgents(handler: (req: UsageAgentsRequest) => HandlerResult<AgentUsagePage>): this { this.agentsHandler = handler; return this; }
  setOrgBilling(data: HandlerResult<OrgBillingOverview>): this { this.orgBillingHandler = () => data; return this; }
  onOrgBilling(handler: () => HandlerResult<OrgBillingOverview>): this { this.orgBillingHandler = handler; return this; }
  onOrgBillingConnect(handler: (provider: string, body: OrgBillingConnectRequest) => HandlerResult<OrgBillingConnection>): this {
    this.orgConnectHandler = handler;
    return this;
  }
  onOrgBillingDisconnect(handler: (provider: string) => HandlerResult<OrgBillingDisconnectResponse>): this {
    this.orgDisconnectHandler = handler;
    return this;
  }
  onOrgBillingReconcile(handler: (provider: string) => HandlerResult<OrgBillingReconciliationReport>): this {
    this.orgReconcileHandler = handler;
    return this;
  }

  install(): this {
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => this.handle(input, init));
    return this;
  }

  private handle(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const url = new URL(rawUrl, "http://localhost");
    const method = (init?.method ?? "GET").toUpperCase();
    const signal = init?.signal ?? undefined;
    const path = url.pathname;

    if (method === "GET" && path === "/api/usage") {
      const req: UsageRequest = {
        days: Number(url.searchParams.get("days") ?? "0"),
        device: url.searchParams.get("device") ?? undefined,
        signal,
      };
      this.usageCalls.push(req);
      const next = this.usageQueue.length > 0 ? this.usageQueue.shift()! : this.usageHandler(req);
      return raceAbort(toResponse(next), signal);
    }

    if (method === "POST" && path === "/api/usage/refresh") {
      const req: UsageRequest = {
        days: Number(url.searchParams.get("days") ?? "0"),
        device: url.searchParams.get("device") ?? undefined,
        signal,
      };
      this.refreshCalls.push(req);
      const next = this.refreshQueue.length > 0 ? this.refreshQueue.shift()! : this.refreshHandler(req);
      return raceAbort(toResponse(next), signal);
    }

    if (method === "GET" && path === "/api/usage/scan") {
      return Promise.resolve(jsonResponse(this.scanData));
    }

    if (method === "GET" && path === "/api/usage/requests") {
      const before = url.searchParams.get("before");
      const req: UsageRequestsRequest = {
        days: Number(url.searchParams.get("days") ?? "0"),
        before: before === null ? undefined : Number(before),
        signal,
      };
      this.requestCalls.push(req);
      return raceAbort(toResponse(this.requestsHandler(req)), signal);
    }

    if (method === "GET" && path === "/api/usage/sessions") {
      const days = url.searchParams.get("days");
      const req: UsageSessionsRequest = {
        days: days === null ? undefined : Number(days),
        thread: url.searchParams.get("thread") ?? undefined,
        signal,
      };
      this.sessionCalls.push(req);
      return raceAbort(toResponse(this.sessionsHandler(req)), signal);
    }

    if (method === "GET" && path === "/api/usage/agents") {
      const days = url.searchParams.get("days");
      const req: UsageAgentsRequest = {
        days: days === null ? undefined : Number(days),
        engine: url.searchParams.get("engine") ?? undefined,
        signal,
      };
      this.agentCalls.push(req);
      return raceAbort(toResponse(this.agentsHandler(req)), signal);
    }

    if (method === "GET" && path === "/api/limits") {
      const req: LimitsRequest = { force: url.searchParams.get("force") === "true", signal };
      this.limitsCalls.push(req);
      const next = this.limitsQueue.length > 0 ? this.limitsQueue.shift()! : this.limitsHandler(req);
      return raceAbort(toResponse(next), signal);
    }

    const engineMatch = method === "GET" ? /^\/api\/engines\/([^/]+)\/limits$/.exec(path) : null;
    if (engineMatch) {
      const req: EngineLimitsRequest = {
        engine: decodeURIComponent(engineMatch[1]!),
        force: url.searchParams.get("force") === "true",
        signal,
      };
      this.engineLimitsCalls.push(req);
      return raceAbort(toResponse(this.engineLimitsHandler(req)), signal);
    }

    if (method === "GET" && path === "/api/engines") {
      this.enginesCalls += 1;
      return Promise.resolve(jsonResponse(this.enginesData));
    }

    if (method === "GET" && path === "/api/usage/billing/org") {
      this.orgBillingCalls.push({ signal });
      return raceAbort(toResponse(this.orgBillingHandler()), signal);
    }
    const orgReconcile = method === "GET" ? /^\/api\/usage\/billing\/org\/([^/]+)\/reconcile$/.exec(path) : null;
    if (orgReconcile) {
      const provider = decodeURIComponent(orgReconcile[1]!);
      this.orgReconcileCalls.push({ provider, signal });
      return raceAbort(toResponse(this.orgReconcileHandler(provider)), signal);
    }
    const orgProvider = /^\/api\/usage\/billing\/org\/([^/]+)$/.exec(path);
    if (orgProvider) {
      const provider = decodeURIComponent(orgProvider[1]!);
      if (method === "PUT") {
        let body: OrgBillingConnectRequest;
        try {
          body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as OrgBillingConnectRequest;
        } catch {
          return Promise.resolve(apiError("invalid_input", "Malformed JSON body.", 400));
        }
        this.orgConnectCalls.push({ provider, body });
        return Promise.resolve(toResponse(this.orgConnectHandler(provider, body)));
      }
      if (method === "DELETE") {
        this.orgDisconnectCalls.push(provider);
        return Promise.resolve(toResponse(this.orgDisconnectHandler(provider)));
      }
    }

    return Promise.resolve(apiError("not_found", `Unhandled ${method} ${path}`, 404));
  }
}

export const createFakeUsageServer = (): FakeUsageServer => new FakeUsageServer().install();
