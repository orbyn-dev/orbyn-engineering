/**
 * A stand-in Forgejo server for `web/e2e/real` specs.
 *
 * It answers only what `crates/orbyn-core/src/issues/forgejo.rs` calls for the issue list, detail, candidates, update
 * and state paths (docs/issues.md, "Forgejo as built" and "As built, Forgejo (R15 PR5)"), all under `/api/v1/repos/{owner}/{repo}`:
 *
 * - `GET  /issues` (the list and the two `limit=1` totals) and `GET /issues/{n}`, `GET /issues/{n}/comments` and
 *   `GET /issues/{n}/timeline` (a detail, which reads the close and reopen entries of the timeline after the comments, and the
 *   stored-issue read an edit makes first); a `PATCH` that changes `state` records one such entry;
 * - `GET  /labels` (candidates, and the name-to-id lookup of an update) and `GET /assignees` (candidates);
 * - `PATCH /issues/{n}` (title, body, assignees by login, and `state` `open|closed`) and `PUT /issues/{n}/labels` (the whole id set);
 * - `POST /issues` (create: number assigned, labels by id, assignees by login), `POST /issues/{n}/comments`, and reactions on an issue
 *   (`/issues/{n}/reactions`) and on a comment (`/issues/comments/{id}/reactions`): `GET` (rows `{ user, content, created_at }`),
 *   `POST` (`{ content }`, one row per user and content word) and `DELETE` (`{ content }`, answers `204`), all as the signed-in user;
 * - `GET  /api/v1/user`, for the `me` filter and the reaction lookup: the signed-in user is always `grace`.
 *
 * Any other method and path answers `404` naming both, so a request the client was never meant to make fails the run loudly.
 * The service reaches it through the debug-only `ORBYN_E2E_TRACKER_ORIGIN_FORGEJO=<origin>` override (`issues/host.rs`).
 *
 * The token travels only in the `Authorization: token ...` header. It is checked here and never recorded, logged or echoed:
 * a request records its method, path, query, its parsed JSON body (the client sends no secret in one) and whether the header
 * matched.
 */
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";

export const FORGEJO_STANDIN_TOKEN = "forgejo-standin-token-0000";

export interface ForgejoLabelFixture {
  id: number;
  name: string;
  color: string;
}

export interface ForgejoPersonFixture {
  login: string;
  full_name?: string;
}

export interface ForgejoTemplateFixture {
  /** Repository folder holding the entry, e.g. `.forgejo/issue_template` or `.gitea/issue_template`. */
  folder: string;
  name: string;
  content?: string;
  type?: "file" | "dir";
}

export interface ForgejoIssueFixture {
  number: number;
  title: string;
  body: string;
  state: "open" | "closed";
  labels: ForgejoLabelFixture[];
  assignees: string[];
  author?: string;
  comments?: { id: number; body: string; user: string }[];
}

export interface RecordedForgejoRequest {
  method: string;
  path: string;
  query: Record<string, string>;
  /** The parsed JSON body of a write, `undefined` when there was none. */
  body?: unknown;
  /** Whether the `Authorization` header was exactly `token <the stand-in's token>`. The header itself is never kept. */
  authorized: boolean;
  /** The status this stand-in answered. */
  status: number;
}

export interface ForgejoStandIn {
  /** `http://127.0.0.1:<port>`: the value for `ORBYN_E2E_TRACKER_ORIGIN_FORGEJO`. */
  origin: string;
  /** The token the stand-in accepts. Only ever sent to it, as the header. */
  token: string;
  /** `owner/repo`, the one repository it serves. */
  scope: string;
  /** Every request, oldest first. */
  requests: RecordedForgejoRequest[];
  /** The repository's labels, as stored. */
  labels: ForgejoLabelFixture[];
  /** The people who can be assigned, as stored. */
  people: ForgejoPersonFixture[];
  /** One issue as the stand-in stores it now (a copy). */
  issue(number: number): ForgejoIssueFixture | undefined;
  /** An issue's comments as stored now, oldest first (a copy). */
  comments(number: number): { id: number; body: string; user: string }[];
  /** The reaction rows stored on an issue or on a comment (by comment id) now: who reacted with which content word. */
  reactions(target: "issue" | "comment", id: number): { login: string; content: string }[];
  /** While on, `GET /issues` (the list and its totals) answers `500`, as a Forgejo that is down for searches does. */
  failSearch(on: boolean): void;
  /**
   * While set, every `POST`, `PUT`, `PATCH` and `DELETE` answers `status` with a Forgejo-style JSON message (and a `Retry-After` header when
   * `retryAfter` is given) and changes nothing; the request is still recorded. `GET` stays normal. `null` switches it off.
   */
  failWrites(status: 500 | 429 | null, options?: { retryAfter?: string }): void;
  /** Replaces the repository's template contents entries served under `/contents/...`. */
  setTemplates(files: ForgejoTemplateFixture[]): void;
  stop(): Promise<void>;
}

export interface ForgejoStandInOptions {
  scope?: string;
  issues?: ForgejoIssueFixture[];
  labels?: ForgejoLabelFixture[];
  people?: ForgejoPersonFixture[];
  templates?: ForgejoTemplateFixture[];
}

const STAMP = "2026-01-01T00:00:00Z";
const LATER = "2026-01-02T00:00:00Z";

export const DEFAULT_FORGEJO_LABELS: ForgejoLabelFixture[] = [
  { id: 1, name: "bug", color: "d73a4a" },
  { id: 2, name: "docs", color: "0075ca" },
  { id: 3, name: "enhancement", color: "a2eeef" },
];

export const DEFAULT_FORGEJO_PEOPLE: ForgejoPersonFixture[] = [
  { login: "ada", full_name: "Ada Lovelace" },
  { login: "grace" },
  { login: "linus", full_name: "Linus T" },
];

export const DEFAULT_FORGEJO_ISSUES: ForgejoIssueFixture[] = [
  { number: 1, title: "Retry the queue", body: "Original body.", state: "open", labels: [{ id: 1, name: "bug", color: "d73a4a" }], assignees: ["ada"], author: "grace", comments: [{ id: 11, body: "Seen on staging.", user: "ada" }] },
  { number: 2, title: "Old report", body: "Done long ago.", state: "closed", labels: [], assignees: [], author: "ada" },
];

function send(response: ServerResponse, status: number, body: unknown, headers: Record<string, string> = {}): void {
  const text = JSON.stringify(body);
  response.writeHead(status, { "content-type": "application/json; charset=utf-8", "cache-control": "no-store", "content-length": Buffer.byteLength(text), ...headers });
  response.end(text);
}

async function readBody(request: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk as Buffer);
  const text = Buffer.concat(chunks).toString("utf8");
  if (!text) return undefined;
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

const object = (value: unknown): Record<string, unknown> => (value && typeof value === "object" ? (value as Record<string, unknown>) : {});

export async function startForgejoStandIn(options: ForgejoStandInOptions = {}): Promise<ForgejoStandIn> {
  const scope = options.scope ?? "acme/widgets";
  const labels = (options.labels ?? DEFAULT_FORGEJO_LABELS).map((label) => ({ ...label }));
  const people = (options.people ?? DEFAULT_FORGEJO_PEOPLE).map((person) => ({ ...person }));
  const issues = new Map<number, ForgejoIssueFixture>();
  for (const issue of options.issues ?? DEFAULT_FORGEJO_ISSUES) issues.set(issue.number, structuredClone(issue));
  let templates: ForgejoTemplateFixture[] = (options.templates ?? []).map((entry) => ({ ...entry }));
  const closedAt = new Map<number, string>();
  /** The close and reopen entries a `state` write recorded, per issue, as the issue `timeline` lists them (other entries are never needed). */
  const timelineEntries = new Map<number, { id: number; type: "close" | "reopen"; created_at: string; user: { login: string } }[]>();
  let nextTimelineEntry = 1;
  const recordTimelineEntry = (number: number, type: "close" | "reopen") => {
    const rows = timelineEntries.get(number) ?? [];
    rows.push({ id: nextTimelineEntry++, type, created_at: LATER, user: { login: "grace" } });
    timelineEntries.set(number, rows);
  };
  const updatedAt = new Map<number, string>();
  for (const issue of issues.values()) if (issue.state === "closed") closedAt.set(issue.number, STAMP);
  const reactionRows = new Map<string, { login: string; content: string }[]>();
  let nextCommentId = 1000;
  const requests: RecordedForgejoRequest[] = [];
  let searchFails = false;
  let writeFailure: { status: 500 | 429; retryAfter?: string } | null = null;
  let origin = "";
  const prefix = `/api/v1/repos/${scope}`;

  const wire = (issue: ForgejoIssueFixture) => ({
    number: issue.number,
    title: issue.title,
    body: issue.body,
    state: issue.state,
    html_url: `${origin}/${scope}/issues/${issue.number}`,
    user: { login: issue.author ?? "grace" },
    assignees: issue.assignees.map((login) => ({ login })),
    labels: issue.labels.map((label) => ({ ...label })),
    comments: issue.comments?.length ?? 0,
    created_at: STAMP,
    updated_at: updatedAt.get(issue.number) ?? STAMP,
    closed_at: issue.state === "closed" ? (closedAt.get(issue.number) ?? LATER) : null,
  });

  const server = createServer(async (request, response) => {
    const url = new URL(request.url ?? "/", "http://stand-in");
    const method = request.method ?? "GET";
    const path = url.pathname;
    const query = Object.fromEntries(url.searchParams.entries());
    const body = method === "GET" ? undefined : await readBody(request);
    const authorized = request.headers.authorization === `token ${FORGEJO_STANDIN_TOKEN}`;
    const record = { method, path, query, ...(body === undefined ? {} : { body }), authorized, status: 0 };
    requests.push(record);
    const answer = (status: number, payload: unknown, headers?: Record<string, string>) => {
      record.status = status;
      send(response, status, payload, headers);
    };
    if (!authorized) return answer(401, { message: "token rejected" });
    if (writeFailure && method !== "GET") {
      const message = writeFailure.status === 429 ? "stand-in Forgejo upstream rate limit detail" : "stand-in Forgejo upstream failure detail";
      return answer(writeFailure.status, { message, url: `${origin}/api/swagger` }, writeFailure.retryAfter === undefined ? undefined : { "retry-after": writeFailure.retryAfter });
    }

    if (method === "GET" && path === "/api/v1/user") return answer(200, { login: "grace" });
    if (path.startsWith(`${prefix}/`)) {
      const rest = path.slice(prefix.length);
      const page = Math.max(1, Number(query.page ?? "1") || 1);
      const limit = Math.max(1, Number(query.limit ?? "50") || 50);
      const paged = <T>(rows: T[]) => rows.slice((page - 1) * limit, page * limit);
      if (method === "GET" && rest === "/labels") return answer(200, paged(labels));
      if (method === "GET" && rest === "/assignees") return answer(200, paged(people));
      if (method === "GET" && rest.startsWith("/contents/")) {
        const wanted = decodeURIComponent(rest.slice("/contents/".length)).replace(/^\/+|\/+$/g, "");
        const entries = templates.filter((entry) => entry.folder.replace(/^\/+|\/+$/g, "") === wanted);
        if (entries.length > 0) {
          return answer(
            200,
            entries.map((entry) => ({
              name: entry.name,
              path: `${wanted}/${entry.name}`,
              type: entry.type ?? "file",
            })),
          );
        }
        const file = templates.find(
          (entry) => (entry.type ?? "file") === "file" && `${entry.folder.replace(/^\/+|\/+$/g, "")}/${entry.name}` === wanted,
        );
        if (file) {
          return answer(200, {
            name: file.name,
            path: wanted,
            type: "file",
            encoding: "base64",
            content: Buffer.from(file.content ?? "", "utf8").toString("base64"),
          });
        }
        return answer(404, { message: "Not Found" });
      }
      if (method === "GET" && rest === "/issues" && searchFails) return answer(500, { message: "stand-in Forgejo is failing searches" });
      if (method === "GET" && rest === "/issues") {
        const wanted = query.state ?? "open";
        const rows = [...issues.values()].filter((issue) => wanted === "all" || issue.state === wanted).sort((a, b) => b.number - a.number);
        return answer(200, paged(rows).map(wire), { "x-total-count": String(rows.length) });
      }
      if (method === "POST" && rest === "/issues") {
        const input = object(body);
        const created: ForgejoIssueFixture = {
          number: Math.max(0, ...issues.keys()) + 1,
          title: typeof input.title === "string" ? input.title : "",
          body: typeof input.body === "string" ? input.body : "",
          state: "open",
          labels: (Array.isArray(input.labels) ? (input.labels as unknown[]) : []).flatMap((id) => labels.filter((label) => label.id === id)),
          assignees: (Array.isArray(input.assignees) ? (input.assignees as unknown[]) : []).filter((login): login is string => typeof login === "string"),
          author: "grace",
          comments: [],
        };
        issues.set(created.number, created);
        return answer(201, wire(created));
      }
      // Reactions: `/issues/{n}/reactions` or `/issues/comments/{id}/reactions`, keyed by the subject they sit on.
      const reaction = /^\/issues\/(?:(\d+)|comments\/(\d+))\/reactions$/.exec(rest);
      if (reaction) {
        const issueNumber = reaction[1] === undefined ? undefined : Number(reaction[1]);
        const commentId = reaction[2] === undefined ? undefined : Number(reaction[2]);
        const exists = issueNumber !== undefined ? issues.has(issueNumber) : [...issues.values()].some((row) => row.comments?.some((comment) => comment.id === commentId));
        if (exists) {
          const key = issueNumber !== undefined ? `issue:${issueNumber}` : `comment:${commentId}`;
          const rows = reactionRows.get(key) ?? [];
          reactionRows.set(key, rows);
          const content = String(object(body).content ?? "");
          const wireRow = (row: { login: string; content: string }) => ({ user: { login: row.login }, content: row.content, created_at: STAMP });
          if (method === "GET") return answer(200, paged(rows).map(wireRow));
          if (method === "POST" && content) {
            if (!rows.some((row) => row.login === "grace" && row.content === content)) rows.push({ login: "grace", content });
            return answer(201, wireRow({ login: "grace", content }));
          }
          if (method === "DELETE" && content) {
            const at = rows.findIndex((row) => row.login === "grace" && row.content === content);
            if (at < 0) return answer(404, { message: "no such reaction" });
            rows.splice(at, 1);
            record.status = 204;
            response.writeHead(204);
            return response.end();
          }
        }
      }
      const match = /^\/issues\/(\d+)(\/comments|\/labels|\/timeline)?$/.exec(rest);
      const issue = match ? issues.get(Number(match[1])) : undefined;
      if (match && issue) {
        const sub = match[2];
        if (method === "GET" && !sub) return answer(200, wire(issue));
        if (method === "GET" && sub === "/comments") {
          return answer(200, (issue.comments ?? []).map((comment) => ({ id: comment.id, body: comment.body, user: { login: comment.user }, created_at: STAMP, updated_at: STAMP })));
        }
        if (method === "GET" && sub === "/timeline") return answer(200, paged(timelineEntries.get(issue.number) ?? []));
        if (method === "POST" && sub === "/comments") {
          const text = object(body).body;
          if (typeof text !== "string") return answer(422, { message: "body is required" });
          nextCommentId += 1;
          const comment = { id: nextCommentId, body: text, user: "grace" };
          issue.comments = [...(issue.comments ?? []), comment];
          updatedAt.set(issue.number, LATER);
          return answer(201, { id: comment.id, body: comment.body, user: { login: comment.user }, created_at: LATER, updated_at: LATER });
        }
        if (method === "PATCH" && !sub) {
          const patch = object(body);
          if (typeof patch.title === "string") issue.title = patch.title;
          if (typeof patch.body === "string") issue.body = patch.body;
          if (Array.isArray(patch.assignees)) issue.assignees = patch.assignees.filter((login): login is string => typeof login === "string");
          if (patch.state === "closed" || patch.state === "open") {
            if (patch.state === "closed" && issue.state !== "closed") {
              closedAt.set(issue.number, LATER);
              recordTimelineEntry(issue.number, "close");
            }
            if (patch.state === "open" && issue.state !== "open") recordTimelineEntry(issue.number, "reopen");
            if (patch.state === "open") closedAt.delete(issue.number);
            issue.state = patch.state;
          }
          updatedAt.set(issue.number, LATER);
          return answer(201, wire(issue));
        }
        if (method === "PUT" && sub === "/labels") {
          const ids = Array.isArray(object(body).labels) ? (object(body).labels as unknown[]) : [];
          issue.labels = ids.flatMap((id) => labels.filter((label) => label.id === id));
          updatedAt.set(issue.number, LATER);
          return answer(200, issue.labels);
        }
      }
    }
    return answer(404, { message: `stand-in Forgejo has no route for ${method} ${path}` });
  });

  await new Promise<void>((done, fail) => {
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => done());
  });
  origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;

  return {
    origin,
    token: FORGEJO_STANDIN_TOKEN,
    scope,
    requests,
    labels,
    people,
    issue: (number) => {
      const found = issues.get(number);
      return found ? structuredClone(found) : undefined;
    },
    comments: (number) => structuredClone(issues.get(number)?.comments ?? []),
    reactions: (target, id) => structuredClone(reactionRows.get(`${target}:${id}`) ?? []),
    failSearch: (on) => {
      searchFails = on;
    },
    failWrites: (status, options) => {
      writeFailure = status === null ? null : { status, ...(options?.retryAfter === undefined ? {} : { retryAfter: options.retryAfter }) };
    },
    setTemplates: (files) => {
      templates = files.map((entry) => ({ ...entry }));
    },
    stop: () =>
      new Promise<void>((done) => {
        server.closeAllConnections();
        server.close(() => done());
      }),
  };
}
