/**
 * Stand-in Linear and Azure DevOps tracker servers for `web/e2e/real` specs.
 *
 * Every request shape answered here is built by:
 * - `crates/orbyn-core/src/issues/linear.rs` — POST `{origin}/graphql`, list/detail/teams/labels/create/comment/
 *   reactions, and the fixed GraphQL documents at lines 60-88;
 * - `crates/orbyn-core/src/issues/linear_edit.rs` — update, state, stored-issue read and candidate pages;
 * - `crates/orbyn-core/src/issues/azure.rs` — WIQL POST, work items, comments, states, tags, teams, members,
 *   create/comment/react, with the Basic auth header at lines 1002-1008;
 * - `crates/orbyn-core/src/issues/azure_edit.rs` — PATCH edits, state moves, tags and team/member pages.
 *
 * The loopback override is `crates/orbyn-core/src/issues/host.rs` (debug builds only), and the shapes mirror
 * `docs/issues.md` plus the fixtures in `linear_tests.rs`, `linear_edit_tests.rs`, `azure_tests.rs` and
 * `azure_edit_tests.rs`. No token is ever logged or put in `requests`.
 */
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import { strict as assert } from "node:assert";
import {
  AZURE_STANDIN_TOKEN,
  LINEAR_STANDIN_TOKEN,
  azureComment,
  azureFilteredIssues,
  azureItem,
  azureStandInState,
  azureStateClosed,
  azureStateOf,
  linearAnswer,
  linearStandInState,
  memberOf,
  record,
  stringValue,
  type AzureIssueFixture,
  type AzureStandInOptions,
  type AzureStandInState,
  type LinearStandInOptions,
  type LinearStandInState,
  type RecordedRequest,
  type StandInServer,
} from "./tracker-standin-fixtures";

export type {
  AzureCommentFixture,
  AzureIssueFixture,
  AzureStandInOptions,
  AzureStandInState,
  AzureStateFixture,
  AzureTagFixture,
  AzureTeamFixture,
  LinearIssueFixture,
  LinearLabelFixture,
  LinearStandInOptions,
  LinearStandInState,
  LinearStateFixture,
  LinearTemplateFixture,
  RecordedRequest,
  StandInComment,
  StandInMember,
  StandInReaction,
} from "./tracker-standin-fixtures";
export { AZURE_STANDIN_TOKEN, LINEAR_STANDIN_TOKEN, defaultAzureState, defaultLinearState } from "./tracker-standin-fixtures";

/** What a stand-in answers to every write while `failWrites` is on. */
export interface WriteFailureOptions {
  /** Sent as the `Retry-After` header of the failing answer, as the tracker would write it ("30", or an HTTP date). */
  retryAfter?: string;
  /**
   * Linear only. `http` (the default) answers the failing status itself; `errors` answers HTTP 200 with a GraphQL
   * `errors` array whose kind is `RATELIMITED` (for 429) or `INTERNAL_SERVER_ERROR` (for 500), which is how Linear
   * reports a rate limit inside a GraphQL answer. Ignored by the Azure DevOps stand-in.
   */
  form?: "http" | "errors";
}

/** A distinctive sentence the failing answers carry, so a spec can prove the service never repeats a tracker's body. */
export const STANDIN_WRITE_FAILURE_DETAIL = "STANDIN-UPSTREAM-DETAIL";

interface ActiveWriteFailure {
  status: 500 | 429;
  retryAfter?: string;
  form: "http" | "errors";
}

function activeWriteFailure(status: 500 | 429 | null, options: WriteFailureOptions | undefined): ActiveWriteFailure | null {
  if (status === null) return null;
  return { status, form: options?.form ?? "http", ...(options?.retryAfter === undefined ? {} : { retryAfter: options.retryAfter }) };
}

function sendWriteFailure(response: ServerResponse, httpStatus: number, retryAfter: string | undefined, body: unknown): void {
  const text = JSON.stringify(body);
  response.writeHead(httpStatus, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
    "content-length": Buffer.byteLength(text),
    ...(retryAfter === undefined ? {} : { "retry-after": retryAfter }),
  });
  response.end(text);
}

export interface LinearStandIn extends StandInServer {
  state: LinearStandInState;
  /**
   * Makes every GraphQL request whose document is a mutation answer `status` (HTTP, or a 200 with an `errors` array
   * with `options.form: "errors"`) without applying it, while still recording it. Reads stay normal. `null` turns it off.
   */
  failWrites(status: 500 | 429 | null, options?: WriteFailureOptions): void;
  /** The recorded requests this stand-in answered with the failure, in order. */
  failedWrites: RecordedRequest[];
  /**
   * Holds every later GraphQL request of this operation (by its name, e.g. `OrbynTeams`) unanswered, after recording it,
   * until the returned function is called. One hold at a time: a new hold replaces the last.
   */
  holdOperation(operation: string): () => void;
}

/** One request body the Azure DevOps stand-in read, as parsed JSON, with the content type the service sent it as. */
export interface RecordedBody {
  method: string;
  path: string;
  query: Record<string, string>;
  contentType: string;
  body: unknown;
}

export interface AzureStandIn extends StandInServer {
  state: AzureStandInState;
  /** Every JSON body the stand-in read, in order (a create's JSON patch, a comment's text, an edit's patch). */
  bodies: RecordedBody[];
  /** The comment reactions now held, as `workItemId:commentId:kind`. */
  reactions: ReadonlySet<string>;
  /**
   * Makes every write (POST, PATCH, PUT or DELETE, but not the WIQL read that is a POST) answer `status` without applying
   * it, while still recording it and reading its body. Reads stay normal. `null` turns it off.
   */
  failWrites(status: 500 | 429 | null, options?: WriteFailureOptions): void;
  /** The recorded requests this stand-in answered with the failure, in order. */
  failedWrites: RecordedRequest[];
}

type RequestHandler = (request: IncomingMessage, response: ServerResponse, url: URL, origin: string) => Promise<void>;

function sendJson(response: ServerResponse, status: number, body: unknown): void {
  const text = JSON.stringify(body);
  response.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
    "content-length": Buffer.byteLength(text),
  });
  response.end(text);
}

function sendEmpty(response: ServerResponse, status: number): void {
  response.writeHead(status, { "cache-control": "no-store" });
  response.end();
}

async function readJson(request: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of request) {
    const buffer = Buffer.isBuffer(chunk) ? chunk : Buffer.from(String(chunk));
    size += buffer.length;
    if (size > 2 * 1024 * 1024) throw new Error("request body is larger than the service accepts");
    chunks.push(buffer);
  }
  const text = Buffer.concat(chunks).toString("utf8");
  return text ? (JSON.parse(text) as unknown) : {};
}

function queryOf(url: URL): Record<string, string> {
  return Object.fromEntries(url.searchParams);
}

function recordRequest(requests: RecordedRequest[], request: IncomingMessage, url: URL, authorized: boolean, operation?: string): void {
  requests.push({
    method: request.method ?? "GET",
    path: url.pathname,
    query: queryOf(url),
    ...(operation ? { operation } : {}),
    authorized,
  });
}

function notFound(response: ServerResponse, request: IncomingMessage, url: URL): void {
  sendJson(response, 404, {
    error: `The tracker stand-in does not model ${request.method ?? "GET"} ${url.pathname}.`,
    method: request.method ?? "GET",
    path: url.pathname,
  });
}

async function startServer(handler: RequestHandler): Promise<{ server: Server; origin: string }> {
  let origin = "";
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? "/", "http://tracker-stand-in");
    void handler(request, response, url, origin).catch((error: unknown) => {
      if (response.headersSent) {
        response.destroy();
        return;
      }
      sendJson(response, 500, { error: `The tracker stand-in failed: ${error instanceof Error ? error.message : String(error)}` });
    });
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      server.off("error", reject);
      resolve();
    });
  });
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("the tracker stand-in has no loopback port");
  origin = `http://127.0.0.1:${address.port}`;
  return { server, origin };
}

function stopServer(server: Server): () => Promise<void> {
  let stopped: Promise<void> | undefined;
  return () => {
    stopped ??= new Promise<void>((resolve, reject) => {
      server.close((error) => (error ? reject(error) : resolve()));
      server.closeAllConnections();
    });
    return stopped;
  };
}

function linearAuthorized(header: string | undefined, token: string): boolean {
  return header === token || header === `Bearer ${token}`;
}

function azureAuthorized(header: string | undefined, token: string): boolean {
  return header === `Basic ${Buffer.from(`:${token}`).toString("base64")}`;
}

function graphqlOperation(query: string): string | undefined {
  const named = /\b(?:query|mutation)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(query);
  return named?.[1] ?? /\{\s*([A-Za-z_][A-Za-z0-9_]*)/.exec(query)?.[1];
}

function linearAuthFailure(response: ServerResponse): void {
  sendJson(response, 401, {
    errors: [{ message: "Authentication required.", extensions: { type: "AUTHENTICATION_ERROR", code: "AUTHENTICATION_ERROR" } }],
  });
}

function azureAuthFailure(response: ServerResponse): void {
  response.setHeader("www-authenticate", 'Basic realm="Azure DevOps"');
  sendJson(response, 401, { message: "The saved token is not valid.", typeKey: "UnauthorizedRequestException", errorCode: 0 });
}

function decodePart(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

function sameProject(prefix: string[], state: AzureStandInState): boolean {
  return prefix.length === 2
    && prefix[0]?.toLowerCase() === state.org.toLowerCase()
    && prefix[1]?.toLowerCase() === state.project.toLowerCase();
}

function azureIssueById(state: AzureStandInState, id: string): AzureIssueFixture | undefined {
  const numeric = Number(id);
  return Number.isInteger(numeric) ? state.issues.find((issue) => issue.id === numeric) : undefined;
}

function nextAzureCommentId(state: AzureStandInState): number {
  return state.issues.reduce((max, issue) => Math.max(max, ...issue.comments.map((comment) => comment.id)), 0) + 1;
}

function applyAzurePatch(state: AzureStandInState, issue: AzureIssueFixture, operations: unknown): void {
  for (const operation of Array.isArray(operations) ? operations : []) {
    const op = record(operation);
    const path = stringValue(op.path);
    const value = op.value;
    if (path === "/fields/System.Title") issue.title = stringValue(value) ?? "";
    if (path === "/fields/System.Description") issue.body = stringValue(value) ?? "";
    if (path === "/fields/System.Tags") issue.labels = (stringValue(value) ?? "").split(";").map((tag) => tag.trim()).filter(Boolean);
    if (path === "/fields/System.AssignedTo") issue.assignee = stringValue(value) || null;
    if (path === "/fields/System.State") {
      issue.state = stringValue(value) ?? issue.state;
      const closed = azureStateClosed(azureStateOf(state, issue.state).category, issue.state);
      issue.closedAt = closed ? new Date().toISOString() : null;
    }
  }
  issue.updatedAt = new Date().toISOString();
}

function azureNotFound(response: ServerResponse, request: IncomingMessage, url: URL, what = "work item"): void {
  sendJson(response, 404, { message: `The tracker stand-in has no ${what}.`, method: request.method ?? "GET", path: url.pathname });
}

export async function startLinearStandIn(options: LinearStandInOptions = {}): Promise<LinearStandIn> {
  const state = linearStandInState(options);
  const token = options.token ?? LINEAR_STANDIN_TOKEN;
  const requests: RecordedRequest[] = [];
  const failedWrites: RecordedRequest[] = [];
  let writeFailure: ActiveWriteFailure | null = null;
  let held: { operation: string; open: Promise<void> } | null = null;
  const { server, origin } = await startServer(async (request, response, url) => {
    const authorized = linearAuthorized(request.headers.authorization, token);
    if (request.method === "POST" && url.pathname === "/graphql") {
      let body: unknown;
      try {
        body = await readJson(request);
      } catch {
        recordRequest(requests, request, url, authorized);
        sendJson(response, 400, { errors: [{ message: "The request body is not JSON." }] });
        return;
      }
      const parsed = record(body);
      const query = stringValue(parsed.query) ?? "";
      const operation = graphqlOperation(query);
      recordRequest(requests, request, url, authorized, operation);
      const recorded = requests.at(-1);
      if (recorded) recorded.variables = record(parsed.variables);
      if (!authorized) {
        linearAuthFailure(response);
        return;
      }
      const gate = held;
      if (gate && gate.operation === operation) await gate.open;
      if (writeFailure && query.trimStart().startsWith("mutation")) {
        if (recorded) failedWrites.push(recorded);
        const detail = `${STANDIN_WRITE_FAILURE_DETAIL} for ${token}`;
        if (writeFailure.form === "errors") {
          const code = writeFailure.status === 429 ? "RATELIMITED" : "INTERNAL_SERVER_ERROR";
          sendWriteFailure(response, 200, writeFailure.retryAfter, {
            errors: [{ message: detail, extensions: { type: code.toLowerCase(), code } }],
            data: null,
          });
        } else {
          sendWriteFailure(response, writeFailure.status, writeFailure.retryAfter, { errors: [{ message: detail }] });
        }
        return;
      }
      // Linear refuses an assignee id it does not know with HTTP 200 and an `invalid input` error (documented error type), and stores nothing.
      const assignee = stringValue(record(record(parsed.variables).input).assigneeId);
      if (operation === "OrbynIssueCreate" && assignee && !state.members.some((member) => member.id === assignee)) {
        sendJson(response, 200, {
          errors: [{ message: "Entity not found: User - Could not find referenced User.", extensions: { type: "invalid input", userError: true } }],
          data: { issueCreate: null },
        });
        return;
      }
      const answer = await linearAnswer(operation, query, record(parsed.variables), state);
      if (answer === "unsupported") {
        sendJson(response, 501, { errors: [{ message: `The tracker stand-in does not model ${operation}.`, extensions: { code: "UNSUPPORTED" } }] });
      } else if (answer === "unknown") {
        notFound(response, request, url);
      } else {
        sendJson(response, 200, { data: answer });
      }
      return;
    }
    recordRequest(requests, request, url, authorized);
    if (!authorized) {
      linearAuthFailure(response);
      return;
    }
    notFound(response, request, url);
  });
  return {
    origin,
    requests,
    stop: stopServer(server),
    token,
    state,
    failedWrites,
    failWrites: (status, options) => {
      writeFailure = activeWriteFailure(status, options);
    },
    holdOperation: (operation) => {
      let open: () => void = () => undefined;
      const gate = new Promise<void>((resolve) => {
        open = resolve;
      });
      const mine = { operation, open: gate };
      held = mine;
      return () => {
        if (held === mine) held = null;
        open();
      };
    },
  };
}

export async function startAzureStandIn(options: AzureStandInOptions = {}): Promise<AzureStandIn> {
  const state = azureStandInState(options);
  const token = options.token ?? AZURE_STANDIN_TOKEN;
  const requests: RecordedRequest[] = [];
  const reactions = new Set<string>();
  const bodies: RecordedBody[] = [];
  const failedWrites: RecordedRequest[] = [];
  let writeFailure: ActiveWriteFailure | null = null;
  const { server, origin } = await startServer(async (request, response, url) => {
    const read = async (): Promise<unknown> => {
      const body = await readJson(request);
      bodies.push({ method: request.method ?? "GET", path: url.pathname, query: queryOf(url), contentType: request.headers["content-type"] ?? "", body });
      return body;
    };
    const authorized = azureAuthorized(request.headers.authorization, token);
    recordRequest(requests, request, url, authorized);
    if (!authorized) {
      azureAuthFailure(response);
      return;
    }
    const method = request.method ?? "GET";
    const parts = url.pathname.split("/").filter(Boolean).map(decodePart);
    const api = parts.findIndex((part) => part.toLowerCase() === "_apis");
    if (api < 0) {
      notFound(response, request, url);
      return;
    }
    const area = parts[api + 1]?.toLowerCase();
    if (area === "wit") {
      if (!sameProject(parts.slice(0, api), state)) {
        notFound(response, request, url);
        return;
      }
      const rest = parts.slice(api + 2).map((part) => part.toLowerCase());
      const raw = parts.slice(api + 2);
      const isWrite = method !== "GET" && method !== "HEAD" && !(method === "POST" && rest.length === 1 && rest[0] === "wiql");
      if (writeFailure && isWrite) {
        await read().catch(() => undefined);
        const recorded = requests.at(-1);
        if (recorded) failedWrites.push(recorded);
        sendWriteFailure(response, writeFailure.status, writeFailure.retryAfter, {
          message: `${STANDIN_WRITE_FAILURE_DETAIL} for ${token}`,
          typeKey: "StandInWriteFailure",
          errorCode: 0,
        });
        return;
      }
      if (method === "POST" && rest.length === 1 && rest[0] === "wiql") {
        const body = record(await read());
        const wiql = stringValue(body.query) ?? "";
        const top = Math.max(0, Number(url.searchParams.get("$top") ?? "50") || 50);
        const rows = azureFilteredIssues(state, wiql).slice(0, top);
        sendJson(response, 200, {
          queryType: "flat",
          queryResultType: "workItem",
          asOf: new Date().toISOString(),
          workItems: rows.map((issue) => ({ id: issue.id, url: `${origin}/${state.org}/${state.project}/_apis/wit/workItems/${issue.id}` })),
        });
        return;
      }
      if (rest[0] === "workitemtypes") {
        if (rest.length === 1) {
          sendJson(response, 200, { count: state.workItemTypes.length, value: state.workItemTypes.map((name) => ({ name, isDisabled: false })) });
        } else if (rest[2] === "states") {
          sendJson(response, 200, { count: state.states.length, value: state.states.map((row) => ({ name: row.name, category: row.category })) });
        } else {
          azureNotFound(response, request, url, "work item type");
        }
        return;
      }
      if (rest[0] === "tags" && rest.length === 1) {
        sendJson(response, 200, { count: state.tags.length, value: state.tags.map((tag) => ({ id: tag.id, name: tag.name, url: `${origin}/${state.org}/${state.project}/_apis/wit/tags/${tag.id}` })) });
        return;
      }
      if (rest[0] !== "workitems") {
        notFound(response, request, url);
        return;
      }
      if (rest.length === 1 && method === "GET") {
        const ids = (url.searchParams.get("ids") ?? "").split(",").map(Number).filter(Number.isInteger);
        const items = ids.map((id) => state.issues.find((issue) => issue.id === id)).filter((issue): issue is AzureIssueFixture => Boolean(issue));
        sendJson(response, 200, { count: items.length, value: items.map((issue) => azureItem(state, issue, origin)) });
        return;
      }
      if (rest.length === 2 && rest[1]?.startsWith("$") && method === "POST") {
        const kind = raw[1]?.slice(1) ?? state.workItemTypes[0] ?? "Bug";
        const body = await read();
        const input = Array.isArray(body) ? body.map((entry) => record(entry)) : [];
        const field = (path: string) => stringValue(input.find((entry) => entry.path === path)?.value);
        const id = state.issues.reduce((max, issue) => Math.max(max, issue.id), 0) + 1;
        const now = new Date().toISOString();
        const issue: AzureIssueFixture = {
          id,
          title: field("/fields/System.Title") ?? "",
          body: field("/fields/System.Description") ?? "",
          state: state.states.find((row) => !azureStateClosed(row.category, row.name))?.name ?? state.states[0]?.name ?? "New",
          workItemType: kind,
          labels: (field("/fields/System.Tags") ?? "").split(";").map((tag) => tag.trim()).filter(Boolean),
          assignee: field("/fields/System.AssignedTo") ?? null,
          author: memberOf(state.members, state.viewerId)?.login ?? state.viewerId,
          createdAt: now,
          updatedAt: now,
          comments: [],
        };
        state.issues.push(issue);
        sendJson(response, 200, azureItem(state, issue, origin));
        return;
      }
      const issueId = rest[1];
      if (rest.length === 2 && issueId && method === "GET") {
        const issue = azureIssueById(state, issueId);
        if (!issue) {
          azureNotFound(response, request, url);
          return;
        }
        sendJson(response, 200, azureItem(state, issue, origin));
        return;
      }
      if (rest.length === 3 && issueId && rest[2] === "comments" && (method === "GET" || method === "POST")) {
        const issue = azureIssueById(state, issueId);
        if (!issue) {
          azureNotFound(response, request, url);
          return;
        }
        if (method === "GET") {
          const rows = [...issue.comments].sort((a, b) => a.createdAt.localeCompare(b.createdAt)).slice(0, 50);
          sendJson(response, 200, { totalCount: issue.comments.length, count: rows.length, comments: rows.map((row) => azureComment(state, row)) });
        } else {
          const body = record(await read());
          const now = new Date().toISOString();
          const comment = { id: nextAzureCommentId(state), body: stringValue(body.text) ?? "", author: memberOf(state.members, state.viewerId)?.login ?? state.viewerId, createdAt: now };
          issue.comments.push(comment);
          issue.updatedAt = now;
          sendJson(response, 200, azureComment(state, comment));
        }
        return;
      }
      if (rest.length === 6 && issueId && rest[2] === "comments" && rest[4] === "reactions") {
        const issue = azureIssueById(state, issueId);
        const comment = issue?.comments.find((row) => String(row.id) === rest[3]);
        const kind = rest[5] ?? "";
        await read();
        if (!issue || !comment) {
          azureNotFound(response, request, url, "work item comment");
          return;
        }
        if (!["like", "dislike", "smile", "hooray", "confused", "heart"].includes(kind)) {
          sendJson(response, 400, { message: "Azure DevOps has no such reaction." });
          return;
        }
        const key = `${issue.id}:${comment.id}:${kind}`;
        if (method === "PUT") {
          reactions.add(key);
          sendJson(response, 200, { type: kind, count: 1 });
        } else if (method === "DELETE" && reactions.delete(key)) {
          sendEmpty(response, 204);
        } else {
          azureNotFound(response, request, url, "comment reaction");
        }
        return;
      }
      if (rest.length === 2 && issueId && method === "PATCH") {
        const issue = azureIssueById(state, issueId);
        if (!issue) {
          azureNotFound(response, request, url);
          return;
        }
        applyAzurePatch(state, issue, await read());
        sendJson(response, 200, azureItem(state, issue, origin));
        return;
      }
      notFound(response, request, url);
      return;
    }
    if (area === "projects") {
      if (parts.slice(0, api).length !== 1 || parts[0]?.toLowerCase() !== state.org.toLowerCase()) {
        notFound(response, request, url);
        return;
      }
      const rest = parts.slice(api + 2).map((part) => part.toLowerCase());
      const project = rest[0];
      if (project !== state.project.toLowerCase()) {
        notFound(response, request, url);
        return;
      }
      if (rest.length === 2 && rest[1] === "teams" && method === "GET") {
        sendJson(response, 200, { count: state.teams.length, value: state.teams });
        return;
      }
      if (rest.length === 4 && rest[1] === "teams" && rest[3] === "members" && method === "GET") {
        const team = state.teams.find((row) => row.id.toLowerCase() === rest[2]);
        if (!team) {
          azureNotFound(response, request, url, "team");
          return;
        }
        const skip = Math.max(0, Number(url.searchParams.get("$skip") ?? "0") || 0);
        const top = Math.max(1, Number(url.searchParams.get("$top") ?? "100") || 100);
        const rows = state.members.slice(skip, skip + top).map((member) => ({
          identity: { id: member.id, uniqueName: member.login, displayName: member.name },
        }));
        sendJson(response, 200, { count: rows.length, value: rows });
        return;
      }
      notFound(response, request, url);
      return;
    }
    notFound(response, request, url);
  });
  return {
    origin,
    requests,
    stop: stopServer(server),
    token,
    state,
    bodies,
    reactions,
    failedWrites,
    failWrites: (status, options) => {
      writeFailure = activeWriteFailure(status, options);
    },
  };
}

/**
 * Starts both stand-ins and exercises the requests a real spec makes first. Plain exported function, not a test
 * runner: a spec (or a person) can `await selfCheckTrackerStandIn()` before a run. Throws on a mismatch.
 */
export async function selfCheckTrackerStandIn(): Promise<string> {
  const linear = await startLinearStandIn();
  const azure = await startAzureStandIn();
  const request = async (url: string, init: RequestInit = {}) => {
    const response = await fetch(url, init);
    return { status: response.status, text: await response.text() };
  };
  try {
    const linearPost = (query: string, variables: Record<string, unknown>, token = linear.token) =>
      request(`${linear.origin}/graphql`, {
        method: "POST",
        headers: { authorization: token, "content-type": "application/json" },
        body: JSON.stringify({ query, variables }),
      });
    const teams = await linearPost("query OrbynTeams { teams(first: 20) { nodes { key } } }", {});
    assert.equal(teams.status, 200);
    assert.match(teams.text, /"key":"ENG"/);
    const list = await linearPost(
      "query OrbynIssues($team:String!,$first:Int!){issues(filter:{team:{key:{eq:$team}}},first:$first){nodes{identifier title} pageInfo{hasNextPage endCursor}}}",
      { team: "ENG", first: 50 },
    );
    assert.match(list.text, /"identifier":"ENG-1"/);
    assert.match(list.text, /"state":\{"name":"In Progress"/);
    assert.match(list.text, /ENG-3/);
    const detail = await linearPost(
      "query OrbynIssue($id:String!){issue(id:$id){identifier description comments(first:50){nodes{id body}}}}",
      { id: "ENG-1" },
    );
    assert.match(detail.text, /Crash on start/);
    assert.match(detail.text, /reproduce/);
    assert.equal((await linearPost("query OrbynTeams { teams(first: 20) { nodes { key } } }", {}, "wrong-token")).status, 401);
    assert.ok(linear.requests.some((entry) => entry.operation === "OrbynIssues" && entry.authorized));
    assert.ok(linear.requests.some((entry) => !entry.authorized));
    assert.ok(!JSON.stringify(linear.requests).includes(linear.token));
    const missing = await request(`${linear.origin}/nope`, { headers: { authorization: linear.token } });
    assert.equal(missing.status, 404);
    assert.match(missing.text, /GET \/nope/);

    const wiql = await request(`${azure.origin}/acme/Orbyn/_apis/wit/wiql?api-version=7.1&$top=50`, {
      method: "POST",
      headers: { authorization: `Basic ${Buffer.from(`:${azure.token}`).toString("base64")}`, "content-type": "application/json" },
      body: JSON.stringify({ query: "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.WorkItemType] <> 'Test Case' AND ([System.State] <> 'Closed' AND [System.State] <> 'Done' AND [System.State] <> 'Resolved' AND [System.State] <> 'Removed' AND [System.State] <> 'Completed') ORDER BY [System.ChangedDate] DESC" }),
    });
    assert.equal(wiql.status, 200);
    assert.match(wiql.text, /"id":1/);
    assert.ok(!wiql.text.includes('"id":3'), "the closed fixture is filtered out");
    const items = await request(`${azure.origin}/acme/Orbyn/_apis/wit/workitems?ids=1,2&fields=System.Id&api-version=7.1`, {
      headers: { authorization: `Basic ${Buffer.from(`:${azure.token}`).toString("base64")}` },
    });
    assert.match(items.text, /Crash on start/);
    const item = await request(`${azure.origin}/acme/Orbyn/_apis/wit/workitems/1?api-version=7.1`, {
      headers: { authorization: `Basic ${Buffer.from(`:${azure.token}`).toString("base64")}` },
    });
    assert.match(item.text, /"fields"/);
    const comments = await request(`${azure.origin}/acme/Orbyn/_apis/wit/workItems/1/comments?$top=50&order=asc&api-version=7.1-preview.4`, {
      headers: { authorization: `Basic ${Buffer.from(`:${azure.token}`).toString("base64")}` },
    });
    assert.match(comments.text, /reproduce/);
    const badAzure = await request(`${azure.origin}/acme/Orbyn/_apis/wit/workitems/1?api-version=7.1`, {
      headers: { authorization: "Basic wrong" },
    });
    assert.equal(badAzure.status, 401);
    assert.ok(azure.requests.some((entry) => !entry.authorized));
    assert.ok(!JSON.stringify(azure.requests).includes(azure.token));
    const missingAzure = await request(`${azure.origin}/nope`, {
      headers: { authorization: `Basic ${Buffer.from(`:${azure.token}`).toString("base64")}` },
    });
    assert.equal(missingAzure.status, 404);
    assert.match(missingAzure.text, /GET \/nope/);
    return "tracker stand-ins: Linear and Azure reads, auth failures and unknown routes passed";
  } finally {
    await linear.stop();
    await azure.stop();
  }
}
