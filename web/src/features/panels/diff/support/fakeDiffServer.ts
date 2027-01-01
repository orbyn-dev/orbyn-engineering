import { vi } from "vitest";
import type { BranchInfo, Checkpoint, CommitInfo, EditorInfo, FileContent, FileDiff, PullRequest } from "../../../../api/types";
import type { JjStatus } from "../../../../generated/JjStatus";
import type { ResolvedThreadPath } from "../../../../generated/ResolvedThreadPath";
import type { SemDiffResponse } from "../../../../generated/SemDiffResponse";
import type { SemImpactResponse } from "../../../../generated/SemImpactResponse";

export type MaybePromise<T> = T | Promise<T>;
export type HandlerResult<T> = MaybePromise<T | Response>;

export const GIT_HEADER =
  "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n";
export const HUNK =
  "@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n";
export const REDIRECT: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 2, deletions: 1, patch: GIT_HEADER + HUNK };
export const TEST: FileDiff = { path: "auth/redirect.test.ts", status: "modified", additions: 2, deletions: 2, patch: "@@ -1,2 +1,2 @@\n-old test\n+new test\n same\n" };
export const BRANCHES: BranchInfo[] = [
  { name: "main", current: false, remote: false },
  { name: "develop", current: false, remote: false },
  { name: "fix/login", current: true, remote: false },
];

export const MANY = (count: number): FileDiff[] =>
  Array.from({ length: count }, (_, at) => ({
    path: `src/f-${String(at).padStart(3, "0")}.ts`, status: "modified", additions: 1, deletions: 0, patch: `@@ -1 +1 @@\n-a\n+b${at}\n`,
  }));

export interface DiffRequest {
  threadId: string;
  scope?: string;
  run?: string;
  sha?: string;
  base?: string;
  repoId?: string;
  scopeQuery?: string;
  signal?: AbortSignal;
}

export interface SemDiffRequest { projectId: string; threadId?: string; range?: string; staged: boolean; signal?: AbortSignal }
export interface SemImpactRequest { projectId: string; threadId?: string; target?: string; diff?: string; file?: string; tests: boolean; signal?: AbortSignal }
export interface OpenEditorRequest { threadId: string; path: string; editor: string; line?: number; column?: number; repo_id?: string }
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

function parseBody(init?: RequestInit): Record<string, unknown> {
  if (typeof init?.body !== "string" || !init.body) return {};
  return JSON.parse(init.body) as Record<string, unknown>;
}

function buildScopeQuery(params: URLSearchParams): string | undefined {
  const scope = params.get("scope") ?? undefined;
  if (!scope) return undefined;
  const parts = [scope];
  for (const key of ["run", "sha", "base"]) {
    const val = params.get(key);
    if (val !== null) parts.push(`${key}=${val}`);
  }
  return parts.join("&");
}

export class FakeDiffServer {
  readonly diffCalls: DiffRequest[] = [];
  readonly branchesCalls: Array<{ threadId: string; repoId?: string }> = [];
  readonly fileReadCalls: Array<{ threadId: string; path: string; repoId?: string }> = [];
  readonly openEditorCalls: OpenEditorRequest[] = [];
  readonly restoreCalls: Array<{ threadId: string; run_id: string; point: string }> = [];
  readonly semDiffCalls: SemDiffRequest[] = [];
  readonly semImpactCalls: SemImpactRequest[] = [];

  private diffHandler: (req: DiffRequest) => HandlerResult<FileDiff[]> = () => [REDIRECT, TEST];
  private checkpointsHandler: () => HandlerResult<Checkpoint[]> = () => [];
  private commitsData: CommitInfo[] = [];
  private jjData: JjStatus | null = null;
  private branchesHandler: () => HandlerResult<BranchInfo[]> = () => BRANCHES;
  private pullsData: PullRequest[] = [];
  private resolveHandler: (path: string) => HandlerResult<ResolvedThreadPath> = (path) => ({
    cwd: "/repo", checkout_path: path, repository_path: path,
  });
  private fileHandler: (path: string) => HandlerResult<FileContent> = (path) =>
    apiError("not_found", `No file ${path}`, 404);
  private editorsData: EditorInfo[] = [{ id: "code", name: "VS Code", launchable: true } as unknown as EditorInfo];
  private semDiffQueue: Array<HandlerResult<SemDiffResponse>> = [];
  private semDiffHandler: (req: SemDiffRequest) => HandlerResult<SemDiffResponse> = () =>
    apiError("unavailable", "sem not configured", 503);
  private semImpactQueue: Array<HandlerResult<SemImpactResponse>> = [];
  private semImpactHandler: (req: SemImpactRequest) => HandlerResult<SemImpactResponse> = () =>
    apiError("unavailable", "sem impact not configured", 503);
  private originalGetBoundingClientRect: typeof HTMLElement.prototype.getBoundingClientRect | null = null;

  setDiff(files: HandlerResult<FileDiff[]>): this { this.diffHandler = () => files; return this; }
  onDiff(handler: (req: DiffRequest) => HandlerResult<FileDiff[]>): this { this.diffHandler = handler; return this; }
  setCheckpoints(list: Checkpoint[]): this { this.checkpointsHandler = () => list; return this; }
  onCheckpoints(handler: () => HandlerResult<Checkpoint[]>): this { this.checkpointsHandler = handler; return this; }
  setCommits(list: CommitInfo[]): this { this.commitsData = list; return this; }
  setJjStatus(status: JjStatus | null): this { this.jjData = status; return this; }
  setBranches(result: HandlerResult<BranchInfo[]>): this { this.branchesHandler = () => result; return this; }
  onFile(handler: (path: string) => HandlerResult<FileContent>): this { this.fileHandler = handler; return this; }
  setSemDiff(result: HandlerResult<SemDiffResponse>): this { this.semDiffHandler = () => result; return this; }
  onSemDiff(handler: (req: SemDiffRequest) => HandlerResult<SemDiffResponse>): this { this.semDiffHandler = handler; return this; }
  queueSemDiff(...items: Array<HandlerResult<SemDiffResponse>>): this { this.semDiffQueue.push(...items); return this; }
  setSemImpact(result: HandlerResult<SemImpactResponse>): this { this.semImpactHandler = () => result; return this; }
  onSemImpact(handler: (req: SemImpactRequest) => HandlerResult<SemImpactResponse>): this { this.semImpactHandler = handler; return this; }

  stubPanelWidth(width: number): this {
    if (!this.originalGetBoundingClientRect) {
      this.originalGetBoundingClientRect = HTMLElement.prototype.getBoundingClientRect;
    }
    HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
      const w = this.classList.contains("x2-pbody") ? width : 0;
      return { width: w, height: 0, top: 0, left: 0, right: w, bottom: 0, x: 0, y: 0, toJSON: () => ({}) };
    };
    return this;
  }

  restore(): void {
    if (this.originalGetBoundingClientRect) {
      HTMLElement.prototype.getBoundingClientRect = this.originalGetBoundingClientRect;
      this.originalGetBoundingClientRect = null;
    }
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

    if (method === "GET" && path === "/api/editors") return Promise.resolve(jsonResponse(this.editorsData));

    const threadMatch = /^\/api\/threads\/([^/]+)\/(.+)$/.exec(path);
    if (threadMatch) {
      const threadId = decodeURIComponent(threadMatch[1]!);
      const rest = threadMatch[2]!;
      const repoId = url.searchParams.get("repo_id") ?? undefined;

      if (method === "GET" && rest === "diff") {
        const req: DiffRequest = {
          threadId,
          scope: url.searchParams.get("scope") ?? undefined,
          run: url.searchParams.get("run") ?? undefined,
          sha: url.searchParams.get("sha") ?? undefined,
          base: url.searchParams.get("base") ?? undefined,
          repoId,
          scopeQuery: buildScopeQuery(url.searchParams),
          signal,
        };
        this.diffCalls.push(req);
        return raceAbort(toResponse(this.diffHandler(req)), signal);
      }
      if (method === "GET" && rest === "checkpoints") return raceAbort(toResponse(this.checkpointsHandler()), signal);
      if (method === "GET" && rest === "commits") return Promise.resolve(jsonResponse(this.commitsData));
      if (method === "GET" && rest === "jj") return Promise.resolve(jsonResponse(this.jjData));
      if (method === "GET" && rest === "branches") {
        this.branchesCalls.push({ threadId, repoId });
        return raceAbort(toResponse(this.branchesHandler()), signal);
      }
      if (method === "GET" && rest === "pulls") return Promise.resolve(jsonResponse(this.pullsData));
      if (method === "POST" && rest === "paths/resolve") {
        return raceAbort(toResponse(this.resolveHandler(String(parseBody(init).path ?? ""))), signal);
      }
      if (method === "GET" && rest === "files/content") {
        const filePath = url.searchParams.get("path") ?? "";
        this.fileReadCalls.push({ threadId, path: filePath, repoId });
        return raceAbort(toResponse(this.fileHandler(filePath)), signal);
      }
      if (method === "POST" && rest === "files/open") {
        this.openEditorCalls.push({ threadId, ...(parseBody(init) as Omit<OpenEditorRequest, "threadId">) });
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (method === "POST" && rest === "restore") {
        const body = parseBody(init);
        this.restoreCalls.push({ threadId, run_id: String(body.run_id ?? ""), point: String(body.point ?? "") });
        return Promise.resolve(new Response(null, { status: 204 }));
      }
    }

    const semMatch = method === "GET" ? /^\/api\/projects\/([^/]+)\/sem\/(diff|impact)$/.exec(path) : null;
    if (semMatch) {
      const projectId = decodeURIComponent(semMatch[1]!);
      if (semMatch[2] === "diff") {
        const req: SemDiffRequest = {
          projectId,
          threadId: url.searchParams.get("thread_id") ?? undefined,
          range: url.searchParams.get("range") ?? undefined,
          staged: url.searchParams.get("staged") === "true",
          signal,
        };
        this.semDiffCalls.push(req);
        const next = this.semDiffQueue.length > 0 ? this.semDiffQueue.shift()! : this.semDiffHandler(req);
        return raceAbort(toResponse(next), signal);
      }
      const req: SemImpactRequest = {
        projectId,
        threadId: url.searchParams.get("thread_id") ?? undefined,
        target: url.searchParams.get("target") ?? undefined,
        diff: url.searchParams.get("diff") ?? undefined,
        file: url.searchParams.get("file") ?? undefined,
        tests: url.searchParams.get("tests") === "true",
        signal,
      };
      this.semImpactCalls.push(req);
      const next = this.semImpactQueue.length > 0 ? this.semImpactQueue.shift()! : this.semImpactHandler(req);
      return raceAbort(toResponse(next), signal);
    }

    return Promise.resolve(apiError("not_found", `Unhandled ${method} ${path}`, 404));
  }
}

export const createFakeDiffServer = (): FakeDiffServer => new FakeDiffServer().install();
