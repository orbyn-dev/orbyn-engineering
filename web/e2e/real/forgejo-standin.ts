/**
 * A stand-in Forgejo server for `web/e2e/real` specs.
 *
 * It answers only what `crates/orbyn-core/src/issues/forgejo.rs` calls for the issue list, detail, candidates, update
 * and state paths (docs/issues.md, "Forgejo as built" and "As built, Forgejo (R15 PR5)"), all under `/api/v1/repos/{owner}/{repo}`:
 *
 * - `GET  /issues` (the list and the two `limit=1` totals) and `GET /issues/{n}`, `GET /issues/{n}/comments` (a detail, and the
 *   stored-issue read an edit makes first);
 * - `GET  /labels` (candidates, and the name-to-id lookup of an update) and `GET /assignees` (candidates);
 * - `PATCH /issues/{n}` (title, body, assignees by login, and `state` `open|closed`) and `PUT /issues/{n}/labels` (the whole id set);
 * - `GET  /api/v1/user`, for the `me` filter.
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
  /** While on, `GET /issues` (the list and its totals) answers `500`, as a Forgejo that is down for searches does. */
  failSearch(on: boolean): void;
  stop(): Promise<void>;
}

export interface ForgejoStandInOptions {
  scope?: string;
  issues?: ForgejoIssueFixture[];
  labels?: ForgejoLabelFixture[];
  people?: ForgejoPersonFixture[];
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
  const closedAt = new Map<number, string>();
  const updatedAt = new Map<number, string>();
  for (const issue of issues.values()) if (issue.state === "closed") closedAt.set(issue.number, STAMP);
  const requests: RecordedForgejoRequest[] = [];
  let searchFails = false;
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

    if (method === "GET" && path === "/api/v1/user") return answer(200, { login: "grace" });
    if (path.startsWith(`${prefix}/`)) {
      const rest = path.slice(prefix.length);
      const page = Math.max(1, Number(query.page ?? "1") || 1);
      const limit = Math.max(1, Number(query.limit ?? "50") || 50);
      const paged = <T>(rows: T[]) => rows.slice((page - 1) * limit, page * limit);
      if (method === "GET" && rest === "/labels") return answer(200, paged(labels));
      if (method === "GET" && rest === "/assignees") return answer(200, paged(people));
      if (method === "GET" && rest === "/issues" && searchFails) return answer(500, { message: "stand-in Forgejo is failing searches" });
      if (method === "GET" && rest === "/issues") {
        const wanted = query.state ?? "open";
        const rows = [...issues.values()].filter((issue) => wanted === "all" || issue.state === wanted).sort((a, b) => b.number - a.number);
        return answer(200, paged(rows).map(wire), { "x-total-count": String(rows.length) });
      }
      const match = /^\/issues\/(\d+)(\/comments|\/labels)?$/.exec(rest);
      const issue = match ? issues.get(Number(match[1])) : undefined;
      if (match && issue) {
        const sub = match[2];
        if (method === "GET" && !sub) return answer(200, wire(issue));
        if (method === "GET" && sub === "/comments") {
          return answer(200, (issue.comments ?? []).map((comment) => ({ id: comment.id, body: comment.body, user: { login: comment.user }, created_at: STAMP, updated_at: STAMP })));
        }
        if (method === "PATCH" && !sub) {
          const patch = object(body);
          if (typeof patch.title === "string") issue.title = patch.title;
          if (typeof patch.body === "string") issue.body = patch.body;
          if (Array.isArray(patch.assignees)) issue.assignees = patch.assignees.filter((login): login is string => typeof login === "string");
          if (patch.state === "closed" || patch.state === "open") {
            if (patch.state === "closed" && issue.state !== "closed") closedAt.set(issue.number, LATER);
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
    failSearch: (on) => {
      searchFails = on;
    },
    stop: () =>
      new Promise<void>((done) => {
        server.closeAllConnections();
        server.close(() => done());
      }),
  };
}
