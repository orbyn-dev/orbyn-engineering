/**
 * A stand-in GitLab server for `web/e2e/real` specs.
 *
 * It answers only what `crates/orbyn-core/src/issues/gitlab.rs` calls for the issue detail, candidates, update and state paths
 * (docs/issues.md, "GitLab as built" and "As built, GitLab (R15 PR4)"), all under `/api/v4/projects/{path}` where `{path}` is the
 * project path with every `/` sent as `%2F`:
 *
 * - `GET /issues/{iid}` and `GET /issues/{iid}/notes` (a detail, and the stored-issue read an edit makes first);
 * - `GET /labels` and `GET /members/all` (candidates, 100 a page);
 * - `PUT /issues/{iid}` (`title`, `description`, `labels` as one comma-joined value, `assignee_ids` as the whole set, and
 *   `state_event` `close|reopen`).
 *
 * Any other method and path answers `404` naming both, so a request the client was never meant to make fails the run loudly.
 * The service reaches it through the debug-only `ORBYN_E2E_TRACKER_ORIGIN_GITLAB=<origin>` override (`issues/host.rs`).
 *
 * The token travels only in the `PRIVATE-TOKEN` header. It is checked here and never recorded, logged or echoed: a request
 * records its method, path (as sent, `%2F` kept), query, its parsed JSON body (the client sends no secret in one) and whether
 * the header matched.
 */
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";

export const GITLAB_STANDIN_TOKEN = "gitlab-standin-token-0000";

export interface GitLabLabelFixture {
  name: string;
  color: string;
}

export interface GitLabPersonFixture {
  id: number;
  username: string;
  name?: string;
}

export interface GitLabIssueFixture {
  iid: number;
  title: string;
  description: string;
  state: "opened" | "closed";
  labels: string[];
  /** Member ids. An id that is no member reads as `user-<id>`, and a write only ever stores member ids. */
  assignees: number[];
  author?: string;
  notes?: { id: number; body: string; user: string; system?: boolean }[];
}

export interface RecordedGitLabRequest {
  method: string;
  /** The path as sent: the project path stays one segment, `acme%2Fwidgets`. */
  path: string;
  query: Record<string, string>;
  /** The parsed JSON body of a write, `undefined` when there was none. */
  body?: unknown;
  /** Whether the `PRIVATE-TOKEN` header was exactly the stand-in's token. The header itself is never kept. */
  authorized: boolean;
  /** The status this stand-in answered. */
  status: number;
}

export interface GitLabStandIn {
  /** `http://127.0.0.1:<port>`: the value for `ORBYN_E2E_TRACKER_ORIGIN_GITLAB`. */
  origin: string;
  /** The token the stand-in accepts. Only ever sent to it, as the header. */
  token: string;
  /** The project path, such as `acme/widgets`: the one project it serves. */
  scope: string;
  /** The path prefix of that project as GitLab is asked for it: `/api/v4/projects/acme%2Fwidgets`. */
  prefix: string;
  /** Every request, oldest first. */
  requests: RecordedGitLabRequest[];
  /** The project's labels, as stored. */
  labels: GitLabLabelFixture[];
  /** The members, as stored. */
  people: GitLabPersonFixture[];
  /** One issue as the stand-in stores it now (a copy). */
  issue(iid: number): GitLabIssueFixture | undefined;
  stop(): Promise<void>;
}

export interface GitLabStandInOptions {
  scope?: string;
  issues?: GitLabIssueFixture[];
  labels?: GitLabLabelFixture[];
  people?: GitLabPersonFixture[];
}

const STAMP = "2026-01-01T00:00:00Z";
const LATER = "2026-01-02T00:00:00Z";

export const DEFAULT_GITLAB_LABELS: GitLabLabelFixture[] = [
  { name: "bug", color: "#d73a4a" },
  { name: "docs", color: "#0075ca" },
  { name: "enhancement", color: "#a2eeef" },
];

export const DEFAULT_GITLAB_PEOPLE: GitLabPersonFixture[] = [
  { id: 11, username: "ada", name: "Ada Lovelace" },
  { id: 12, username: "grace" },
  { id: 13, username: "linus", name: "Linus T" },
];

export const DEFAULT_GITLAB_ISSUES: GitLabIssueFixture[] = [
  { iid: 1, title: "Retry the queue", description: "Original body.", state: "opened", labels: ["bug"], assignees: [11], author: "grace", notes: [{ id: 101, body: "Seen on staging.", user: "ada" }, { id: 102, body: "assigned to ada", user: "grace", system: true }] },
  { iid: 2, title: "Old report", description: "Done long ago.", state: "closed", labels: [], assignees: [], author: "ada" },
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

export async function startGitLabStandIn(options: GitLabStandInOptions = {}): Promise<GitLabStandIn> {
  const scope = options.scope ?? "acme/widgets";
  const labels = (options.labels ?? DEFAULT_GITLAB_LABELS).map((label) => ({ ...label }));
  const people = (options.people ?? DEFAULT_GITLAB_PEOPLE).map((person) => ({ ...person }));
  const issues = new Map<number, GitLabIssueFixture>();
  for (const issue of options.issues ?? DEFAULT_GITLAB_ISSUES) issues.set(issue.iid, structuredClone(issue));
  const closedAt = new Map<number, string>();
  const updatedAt = new Map<number, string>();
  for (const issue of issues.values()) if (issue.state === "closed") closedAt.set(issue.iid, STAMP);
  const requests: RecordedGitLabRequest[] = [];
  let origin = "";
  const prefix = `/api/v4/projects/${scope.replace(/\//g, "%2F")}`;
  const person = (id: number) => people.find((candidate) => candidate.id === id);

  const wire = (issue: GitLabIssueFixture) => ({
    iid: issue.iid,
    title: issue.title,
    description: issue.description,
    state: issue.state,
    web_url: `${origin}/${scope}/-/issues/${issue.iid}`,
    author: { username: issue.author ?? "grace" },
    // An id that is no member still reads as an assignee, so a fixture may carry more than the 50 a read keeps.
    assignees: issue.assignees.map((id) => ({ id, username: person(id)?.username ?? `user-${id}` })),
    labels: [...issue.labels],
    user_notes_count: (issue.notes ?? []).filter((note) => !note.system).length,
    created_at: STAMP,
    updated_at: updatedAt.get(issue.iid) ?? STAMP,
    closed_at: issue.state === "closed" ? (closedAt.get(issue.iid) ?? LATER) : null,
  });

  const server = createServer(async (request, response) => {
    const raw = request.url ?? "/";
    const url = new URL(raw, "http://stand-in");
    // The path is taken as sent: `new URL` keeps `%2F`, which is what makes the project one segment.
    const method = request.method ?? "GET";
    const path = url.pathname;
    const query = Object.fromEntries(url.searchParams.entries());
    const body = method === "GET" ? undefined : await readBody(request);
    const authorized = request.headers["private-token"] === GITLAB_STANDIN_TOKEN;
    const record: RecordedGitLabRequest = { method, path, query, ...(body === undefined ? {} : { body }), authorized, status: 0 };
    requests.push(record);
    const answer = (status: number, payload: unknown, headers?: Record<string, string>) => {
      record.status = status;
      send(response, status, payload, headers);
    };
    if (!authorized) return answer(401, { message: "401 Unauthorized" });

    if (path.startsWith(`${prefix}/`)) {
      const rest = path.slice(prefix.length);
      const page = Math.max(1, Number(query.page ?? "1") || 1);
      const perPage = Math.max(1, Number(query.per_page ?? "20") || 20);
      const paged = <T>(rows: T[]) => rows.slice((page - 1) * perPage, page * perPage);
      if (method === "GET" && rest === "/labels") return answer(200, paged(labels));
      if (method === "GET" && rest === "/members/all") return answer(200, paged(people).map((member) => ({ ...member, state: "active" })));
      const match = /^\/issues\/(\d+)(\/notes)?$/.exec(rest);
      const issue = match ? issues.get(Number(match[1])) : undefined;
      if (match && issue) {
        const sub = match[2];
        if (method === "GET" && !sub) return answer(200, wire(issue));
        if (method === "GET" && sub === "/notes") {
          return answer(
            200,
            (issue.notes ?? []).map((note) => ({ id: note.id, body: note.body, author: { username: note.user }, system: note.system === true, created_at: STAMP })),
          );
        }
        if (method === "PUT" && !sub) {
          const patch = object(body);
          if (typeof patch.title === "string") issue.title = patch.title;
          if (typeof patch.description === "string") issue.description = patch.description;
          if (typeof patch.labels === "string") issue.labels = patch.labels === "" ? [] : patch.labels.split(",");
          if (Array.isArray(patch.assignee_ids)) issue.assignees = patch.assignee_ids.filter((id): id is number => typeof id === "number" && person(id) !== undefined);
          if (patch.state_event === "close" && issue.state !== "closed") {
            issue.state = "closed";
            closedAt.set(issue.iid, LATER);
          }
          if (patch.state_event === "reopen") {
            issue.state = "opened";
            closedAt.delete(issue.iid);
          }
          updatedAt.set(issue.iid, LATER);
          return answer(200, wire(issue));
        }
      }
    }
    return answer(404, { message: `stand-in GitLab has no route for ${method} ${path}` });
  });

  await new Promise<void>((done, fail) => {
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => done());
  });
  origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;

  return {
    origin,
    token: GITLAB_STANDIN_TOKEN,
    scope,
    prefix,
    requests,
    labels,
    people,
    issue: (iid) => {
      const found = issues.get(iid);
      return found ? structuredClone(found) : undefined;
    },
    stop: () =>
      new Promise<void>((done) => {
        server.closeAllConnections();
        server.close(() => done());
      }),
  };
}
