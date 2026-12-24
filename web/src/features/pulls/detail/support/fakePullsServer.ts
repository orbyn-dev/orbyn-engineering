import { vi } from "vitest";
import type {
  ForgeStatus,
  PreferenceView,
  PullCandidate,
  PullCheck,
  PullCheckLog,
  PullCheckout,
  PullConversation,
  PullDetailsResponse,
  PullFile,
  PullRequest,
  PullRequestDetail,
  PullStack,
  PullTimelineEvent,
  PullWatch,
  Thread,
} from "../../../../api/types";
import type { PullChangeBreakdown } from "../../../../generated/PullChangeBreakdown";
import type { PullRevision } from "../../../../generated/PullRevision";
import type { RepoRow } from "../../../../generated/RepoRow";
import type { ResolvedForgeIdentity } from "../../../../generated/ResolvedForgeIdentity";

export interface RecordedCall {
  method: string;
  path: string;
  url: string;
  query: URLSearchParams;
  body: unknown;
}

export interface CallRecorder<Args extends unknown[] = unknown[], Ret = void> {
  (...args: Args): Ret;
  calls: Args[];
  last(): Args | undefined;
}

export function makeRecorder<Args extends unknown[] = unknown[], Ret = void>(
  impl?: (...args: Args) => Ret,
): CallRecorder<Args, Ret> {
  const calls: Args[] = [];
  const fn = ((...args: Args) => {
    calls.push(args);
    return impl ? impl(...args) : (undefined as Ret);
  }) as CallRecorder<Args, Ret>;
  fn.calls = calls;
  fn.last = () => calls[calls.length - 1];
  return fn;
}

const serialize = (value: unknown) =>
  JSON.stringify(value, (_key, item) => (typeof item === "bigint" ? Number(item) : item));

export const jsonResponse = (data: unknown, status = 200): Response =>
  new Response(serialize(data), { status, headers: { "Content-Type": "application/json" } });

export const emptyResponse = (status = 204): Response => new Response(null, { status });

export const errorResponse = (status: number, code: string, message: string): Response =>
  jsonResponse({ code, message }, status);

export const githubForge = (over: Partial<ForgeStatus> = {}): ForgeStatus => ({
  id: "github",
  name: "GitHub",
  program: "gh",
  installed: true,
  version: null,
  signed_in: true,
  enabled: true,
  accounts: ["me"],
  viewer: "me",
  problem: null,
  ...over,
});

export const signedOutForge = (over: Partial<ForgeStatus> = {}): ForgeStatus =>
  githubForge({ signed_in: false, accounts: [], viewer: undefined, ...over });

export const makeCheck = (over: Partial<PullCheck> = {}): PullCheck => ({
  name: "lint",
  state: "pass",
  url: null,
  workflow: null,
  description: null,
  ...over,
});

export const makePull = (over: Partial<PullRequest> = {}): PullRequest =>
  ({
    number: 142,
    title: "Return to the page people came from",
    url: "https://github.com/o/r/pull/142",
    state: "open",
    head: "fix/login",
    base: "main",
    author: "riley",
    draft: false,
    updated_at: null,
    labels: [],
    review_state: null,
    checks_state: "pass",
    checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
    ...over,
  }) as PullRequest;

export const makePullDetail = (
  pullOver: Partial<PullRequest> = {},
  detailOver: Partial<PullRequestDetail> = {},
): PullRequestDetail =>
  ({
    pull: makePull(pullOver),
    body: "Login now returns people back.",
    checks: [],
    comments: [],
    mergeable: "mergeable",
    reviewers: ["sam"],
    head_sha: "abc",
    base_sha: "def",
    additions: 4,
    deletions: 3,
    changed_files: 2,
    maintainer_can_modify: null,
    auto_merge: false,
    ...detailOver,
  }) as PullRequestDetail;

interface RouteOverride {
  method: string;
  match: string | RegExp;
  once: boolean;
  handler: (call: RecordedCall) => Response | Promise<Response>;
}

export interface DeferredRoute {
  resolveJson(data: unknown, status?: number): void;
  resolveResponse(response: Response): void;
  fail(status: number, code: string, message: string): void;
}

const matches = (pattern: string | RegExp, path: string) =>
  typeof pattern === "string" ? path === pattern : pattern.test(path);

export class FakePullsServer {
  forges: ForgeStatus[] = [githubForge()];
  preferences: PreferenceView[] = [];
  detail: PullRequestDetail = makePullDetail();
  checks: PullCheck[] = [];
  checkLogs: Record<string, PullCheckLog> = {};
  timeline: PullTimelineEvent[] = [];
  conversation: PullConversation = { comments: [], threads: [] };
  files: PullFile[] = [];
  breakdown: PullChangeBreakdown = {
    files: 1n,
    added: 1n,
    modified: 0n,
    deleted: 0n,
    renamed: 0n,
    additions: 3n,
    deletions: 0n,
  };
  linkedThreads: Thread[] = [];
  revisions: PullRevision[] = [];
  stack: PullStack = { layers: [], position: 0 } as unknown as PullStack;
  reviewerCandidates: PullCandidate[] = [];
  labelCandidates: PullCandidate[] = [];
  repos: RepoRow[] = [];
  forgeIdentity: ResolvedForgeIdentity = {
    provider: "github",
    host: "github.com",
    repository: "o/r",
    account: "me",
    rule_scope: "repository",
    rule_target: "o/r",
    rule_label: "repository rule",
    status: "ready",
    available_accounts: ["me"],
    problem: null,
    origin_id: "origin-1",
  };
  details: PullDetailsResponse = { details: [], paused: [] };
  workResult: { id: string } = { id: "t-work" };
  checkoutResult: PullCheckout = { branch: "fix/login", warning: null } as unknown as PullCheckout;
  createdThread: Thread = { id: "t-created", project_id: "p" } as Thread;
  threadPulls: PullRequest[] = [];
  threadWatches: PullWatch[] = [];
  crewRunLink: { task: string } | null = null;
  crewTaskRuns: Record<string, unknown> = {};
  crewTasks: Record<string, unknown> = {};

  recorded: RecordedCall[] = [];
  private overrides: RouteOverride[] = [];

  setPreference(key: string, value: unknown): this {
    this.preferences = [
      ...this.preferences.filter((row) => row.key !== key),
      { key, value } as PreferenceView,
    ];
    return this;
  }

  on(method: string, match: string | RegExp, handler: (call: RecordedCall) => Response | Promise<Response>): this {
    this.overrides.push({ method: method.toUpperCase(), match, once: false, handler });
    return this;
  }

  once(method: string, match: string | RegExp, handler: (call: RecordedCall) => Response | Promise<Response>): this {
    this.overrides.push({ method: method.toUpperCase(), match, once: true, handler });
    return this;
  }

  fail(
    method: string,
    match: string | RegExp,
    status: number,
    code: string,
    message: string,
    options: { once?: boolean } = {},
  ): this {
    const fn = options.once ? this.once.bind(this) : this.on.bind(this);
    return fn(method, match, () => errorResponse(status, code, message));
  }

  networkError(method: string, match: string | RegExp, options: { once?: boolean } = {}): this {
    const fn = options.once ? this.once.bind(this) : this.on.bind(this);
    return fn(method, match, () => Promise.reject(new TypeError("Failed to fetch")));
  }

  defer(method: string, match: string | RegExp, options: { once?: boolean } = {}): DeferredRoute {
    let resolve!: (factory: () => Response) => void;
    const pending = new Promise<() => Response>((res) => {
      resolve = res;
    });
    const fn = options.once ? this.once.bind(this) : this.on.bind(this);
    fn(method, match, async () => (await pending)());
    return {
      resolveJson: (data, status = 200) => resolve(() => jsonResponse(data, status)),
      resolveResponse: (response) => resolve(() => response.clone()),
      fail: (status, code, message) => resolve(() => errorResponse(status, code, message)),
    };
  }

  hang(method: string, match: string | RegExp, options: { once?: boolean } = {}): this {
    const fn = options.once ? this.once.bind(this) : this.on.bind(this);
    return fn(method, match, () => new Promise<Response>(() => undefined));
  }

  calls(method: string, match: string | RegExp): RecordedCall[] {
    const upper = method.toUpperCase();
    return this.recorded.filter((call) => call.method === upper && matches(match, call.path));
  }

  lastCall(method: string, match: string | RegExp): RecordedCall | undefined {
    const list = this.calls(method, match);
    return list[list.length - 1];
  }

  clearCalls(): void {
    this.recorded = [];
  }

  install(): this {
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => this.handle(input, init));
    return this;
  }

  private async handle(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const parsed = new URL(rawUrl, "http://localhost");
    const method = (init?.method ?? "GET").toUpperCase();
    let body: unknown;
    if (typeof init?.body === "string" && init.body.length > 0) {
      try {
        body = JSON.parse(init.body);
      } catch {
        body = init.body;
      }
    }
    const call: RecordedCall = {
      method,
      path: parsed.pathname,
      url: rawUrl,
      query: parsed.searchParams,
      body,
    };
    this.recorded.push(call);

    // Match queued one-shot overrides first (FIFO), then persistent overrides (LIFO so later overrides win).
    const onceIdx = this.overrides.findIndex((o) => o.once && o.method === method && matches(o.match, call.path));
    if (onceIdx >= 0) {
      const [override] = this.overrides.splice(onceIdx, 1);
      return override!.handler(call);
    }
    for (let i = this.overrides.length - 1; i >= 0; i -= 1) {
      const override = this.overrides[i]!;
      if (!override.once && override.method === method && matches(override.match, call.path)) {
        return override.handler(call);
      }
    }

    return this.defaultRoute(call);
  }

  private defaultRoute(call: RecordedCall): Response {
    const { method, path, query } = call;

    if (method === "GET" && path === "/api/forges") return jsonResponse(this.forges);
    if (method === "GET" && path === "/api/preferences") return jsonResponse(this.preferences);
    if (method === "POST" && path === "/api/pulls/details") return jsonResponse(this.details);
    if (method === "POST" && path === "/api/threads") return jsonResponse(this.createdThread);
    if (method === "POST" && /^\/api\/threads\/[^/]+\/runs$/.test(path)) return jsonResponse({ id: "r-created" });

    if (method === "GET" && path === "/api/crew/flow/run-link") {
      return this.crewRunLink ? jsonResponse(this.crewRunLink) : errorResponse(404, "not_found", "no task made it");
    }
    const crewRun = method === "GET" && path.match(/^\/api\/crew\/flow\/tasks\/([^/]+)\/run$/);
    if (crewRun) {
      const data = this.crewTaskRuns[decodeURIComponent(crewRun[1]!)];
      return data ? jsonResponse(data) : errorResponse(404, "not_found", "missing");
    }
    const crewTask = method === "GET" && path.match(/^\/api\/crew\/flow\/tasks\/([^/]+)$/);
    if (crewTask) {
      const data = this.crewTasks[decodeURIComponent(crewTask[1]!)];
      return data ? jsonResponse(data) : errorResponse(404, "not_found", "missing");
    }

    if (method === "GET" && /^\/api\/projects\/[^/]+\/repos$/.test(path)) {
      return jsonResponse({ repositories: this.repos });
    }
    if (method === "GET" && /^\/api\/projects\/[^/]+\/forge-identity$/.test(path)) {
      return jsonResponse(this.forgeIdentity);
    }
    if (method === "GET" && /^\/api\/projects\/[^/]+\/pulls\/reviewers$/.test(path)) {
      return jsonResponse(this.reviewerCandidates);
    }
    if (method === "GET" && /^\/api\/projects\/[^/]+\/pulls\/labels$/.test(path)) {
      return jsonResponse(this.labelCandidates);
    }
    if (method === "POST" && /^\/api\/projects\/[^/]+\/workflows\/\d+\/approve$/.test(path)) {
      return emptyResponse();
    }

    const pullMatch = path.match(/^\/api\/projects\/[^/]+\/pulls\/(\d+)(?:\/(.+))?$/);
    if (pullMatch) {
      const sub = pullMatch[2] ?? "";
      if (sub === "" && method === "GET") return jsonResponse(this.detail);
      if (sub === "" && method === "PATCH") return emptyResponse();
      if (sub === "checks" && method === "GET") return jsonResponse(this.checks);
      if (sub === "checks/log" && method === "GET") {
        const checkName = query.get("check") ?? "";
        return jsonResponse(this.checkLogs[checkName] ?? { check: checkName, log: "" });
      }
      if (sub === "checks/rerun" && method === "POST") return emptyResponse();
      if (sub === "timeline" && method === "GET") return jsonResponse(this.timeline);
      if (sub === "comments" && method === "GET") return jsonResponse(this.conversation);
      if (sub === "files" && method === "GET") return jsonResponse(this.files);
      if (sub === "viewed" && method === "POST") return emptyResponse();
      if (sub === "breakdown" && method === "GET") return jsonResponse(this.breakdown);
      if (sub === "linked-threads" && method === "GET") return jsonResponse(this.linkedThreads);
      if (sub === "revisions" && method === "GET") return jsonResponse(this.revisions);
      if (sub === "stack" && method === "GET") return jsonResponse(this.stack);
      if (sub === "review" && method === "POST") return emptyResponse();
      if (sub === "merge" && method === "POST") return emptyResponse();
      if (sub === "action" && method === "POST") return emptyResponse();
      if (sub === "work" && method === "POST") return jsonResponse(this.workResult);
      if (sub === "checkout" && method === "POST") return jsonResponse(this.checkoutResult);
      if (sub === "reviewers" && method === "POST") return emptyResponse();
      if (sub === "labels" && method === "POST") return emptyResponse();
      if (sub === "guide" && method === "GET") return errorResponse(404, "not_found", "no guide");
    }

    const threadMatch = path.match(/^\/api\/threads\/([^/]+)\/(.+)$/);
    if (threadMatch) {
      const sub = threadMatch[2] ?? "";
      if (sub === "pulls" && method === "GET") return jsonResponse(this.threadPulls);
      if (sub === "pulls/refresh" && method === "POST") return jsonResponse(this.threadPulls);
      if (sub === "pulls" && method === "POST") return emptyResponse();
      if (sub === "watches" && method === "GET") return jsonResponse(this.threadWatches);
      const unlinkMatch = sub.match(/^pulls\/(\d+)$/);
      if (unlinkMatch && method === "DELETE") {
        const num = Number(unlinkMatch[1]);
        this.threadPulls = this.threadPulls.filter((entry) => entry.number !== num);
        return emptyResponse();
      }
      if (/^pulls\/\d+\/watch$/.test(sub) && (method === "POST" || method === "DELETE")) {
        return emptyResponse();
      }
    }

    return errorResponse(404, "not_found", `Unhandled fake route: ${method} ${path}`);
  }
}

export function createPullsServer(): FakePullsServer {
  return new FakePullsServer().install();
}
