/**
 * A stand-in GitLab server for `web/e2e/real` specs.
 *
 * It answers only what `crates/orbyn-core/src/issues/gitlab.rs` calls for the issue detail, candidates, update and state paths
 * (docs/issues.md, "GitLab as built" and "As built, GitLab (R15 PR4)"), all under `/api/v4/projects/{path}` where `{path}` is the
 * project path with every `/` sent as `%2F`:
 *
 * - `GET /issues/{iid}`, `GET /issues/{iid}/notes` and `GET /issues/{iid}/resource_state_events` (a detail, which reads the
 *   close and reopen events after the notes, and the stored-issue read an edit makes first); a `PUT` with `state_event` records
 *   one such event;
 * - `GET /labels` and `GET /members/all` (candidates, 100 a page);
 * - `PUT /issues/{iid}` (`title`, `description`, `labels` as one comma-joined value, `assignee_ids` as the whole set, and
 *   `state_event` `close|reopen`);
 * - the write paths of create, comment and react: `POST /issues` (next iid; `title`, `description`, `labels` comma-joined,
 *   `assignee_ids` numeric; answers `201` with the issue), `POST /issues/{iid}/notes` (`body`; answers `201` with the note,
 *   authored by the signed-in user), `GET /api/v4/user` (the signed-in user, outside the project path) and the award list
 *   (`GET`, paged), add (`POST ?name=`, `201`, a repeat is `404` as GitLab's own "already taken") and remove
 *   (`DELETE .../{awardId}`, `204`, only the signed-in user's own) of `.../issues/{iid}/award_emoji` and
 *   `.../issues/{iid}/notes/{noteId}/award_emoji`.
 *
 * Created issues, notes and awards are stored and read back by the GET paths; `issue(iid)` and `awards(iid, note?)` expose
 * what is stored for an assertion. Any other method and path answers `404` naming both, so a request the client was never meant to make fails the run loudly.
 * The service reaches it through the debug-only `ORBYN_E2E_TRACKER_ORIGIN_GITLAB=<origin>` override (`issues/host.rs`).
 *
 * `failWrites(500 | 429 | null, { retryAfter })` makes every POST, PUT and DELETE answer that status with a GitLab-style JSON
 * message (a `429` may carry `Retry-After`) while still recording the request and storing nothing; GETs stay normal.
 *
 * `failListPage(page, 500)` makes `GET /issues` for that one page number answer `500` (recorded), and `holdListPage(page)` holds that page's
 * answer until the returned function is called, so a spec can observe a list page that is still loading.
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

/** One award emoji as stored. `note` is absent for an award on the issue itself. */
export interface GitLabAwardFixture {
  iid: number;
  note?: number;
  /** GitLab's own award name, such as `thumbsup`. */
  name: string;
  /** The username that holds it. */
  user: string;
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
  /** The username `GET /api/v4/user` answers: the signed-in user, the author of every comment written. */
  user: string;
  /** Makes every write (POST, PUT, DELETE) answer `status` without storing it, or `null` to answer normally again. GETs are unaffected. */
  failWrites(status: 500 | 429 | null, options?: { retryAfter?: string }): void;
  /** Makes `GET /issues` for that page number answer `status` (recorded, nothing stored), or `null` to answer normally again. Other pages and routes are unaffected. */
  failListPage(page: number | null, status?: 500): void;
  /** Holds every `GET /issues` for that page number (it is recorded on arrival, answered only after the returned function is called). */
  holdListPage(page: number): () => void;
  /** One issue as the stand-in stores it now (a copy). */
  issue(iid: number): GitLabIssueFixture | undefined;
  /** The awards stored on one issue, or on one of its notes when `note` is given (a copy). */
  awards(iid: number, note?: number): GitLabAwardFixture[];
  stop(): Promise<void>;
}

export interface GitLabStandInOptions {
  scope?: string;
  issues?: GitLabIssueFixture[];
  labels?: GitLabLabelFixture[];
  people?: GitLabPersonFixture[];
  /** The signed-in user's username (default `ada`, a default member). */
  user?: string;
  /** Awards that exist before the run, held by anyone. */
  awards?: GitLabAwardFixture[];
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
  if (body === undefined) {
    response.writeHead(status, { "cache-control": "no-store", "content-length": 0, ...headers });
    response.end();
    return;
  }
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
  const user = options.user ?? "ada";
  const awards = (options.awards ?? []).map((award, index) => ({ ...award, id: 900 + index }));
  let nextAward = 900 + awards.length;
  const awardRow = (award: (typeof awards)[number]) => ({ id: award.id, name: award.name, user: { username: award.user } });
  const closedAt = new Map<number, string>();
  /** The close and reopen events a `state_event` write recorded, per issue, as `resource_state_events` lists them. */
  const stateEvents = new Map<number, { id: number; resource_type: string; state: string; created_at: string; user: { username: string } }[]>();
  let nextStateEvent = 1;
  const recordStateEvent = (iid: number, state: "closed" | "reopened") => {
    const rows = stateEvents.get(iid) ?? [];
    rows.push({ id: nextStateEvent++, resource_type: "Issue", state, created_at: LATER, user: { username: user } });
    stateEvents.set(iid, rows);
  };
  const updatedAt = new Map<number, string>();
  for (const issue of issues.values()) if (issue.state === "closed") closedAt.set(issue.iid, STAMP);
  const requests: RecordedGitLabRequest[] = [];
  let failing: { status: 500 | 429; retryAfter?: string } | null = null;
  let failingPage: { page: number; status: 500 } | null = null;
  const holds = new Map<number, Promise<void>>();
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
    if (method === "GET" && path === "/api/v4/user") return answer(200, { username: user });
    if (method !== "GET" && failing) {
      return answer(
        failing.status,
        { message: failing.status === 429 ? "Retry later (stand-in rate limit)" : "500 Internal Server Error (stand-in upstream detail)" },
        failing.retryAfter === undefined ? {} : { "retry-after": failing.retryAfter },
      );
    }

    if (path.startsWith(`${prefix}/`)) {
      const rest = path.slice(prefix.length);
      const page = Math.max(1, Number(query.page ?? "1") || 1);
      const perPage = Math.max(1, Number(query.per_page ?? "20") || 20);
      const paged = <T>(rows: T[]) => rows.slice((page - 1) * perPage, page * perPage);
      if (method === "GET" && rest === "/labels") return answer(200, paged(labels));
      if (method === "GET" && rest === "/members/all") return answer(200, paged(people).map((member) => ({ ...member, state: "active" })));
      // The list the Issues page reads (state, labels, search, paging) and the totals behind it, as GitLab answers them.
      if (method === "GET" && rest === "/issues_statistics") {
        const all = [...issues.values()];
        return answer(200, { statistics: { counts: { opened: all.filter((row) => row.state === "opened").length, closed: all.filter((row) => row.state === "closed").length, all: all.length } } });
      }
      if (method === "GET" && rest === "/issues") {
        const held = holds.get(page);
        if (held) await held;
        if (failingPage && failingPage.page === page) return answer(failingPage.status, { message: "500 Internal Server Error (stand-in list page)" });
        const wanted = query.state ?? "opened";
        const labelled = (query.labels ?? "").split(",").filter((name) => name !== "");
        const needle = (query.search ?? "").toLowerCase();
        const rows = [...issues.values()]
          .filter((row) => wanted === "all" || row.state === wanted)
          .filter((row) => labelled.every((name) => row.labels.includes(name)))
          .filter((row) => needle === "" || `${row.title} ${row.description}`.toLowerCase().includes(needle))
          .sort((left, right) => right.iid - left.iid);
        const next = page * perPage < rows.length ? String(page + 1) : "";
        return answer(200, paged(rows).map(wire), { "x-next-page": next });
      }
      if (method === "POST" && rest === "/issues") {
        const fields = object(body);
        const iid = Math.max(0, ...issues.keys()) + 1;
        const made: GitLabIssueFixture = {
          iid,
          title: typeof fields.title === "string" ? fields.title : "",
          description: typeof fields.description === "string" ? fields.description : "",
          state: "opened",
          labels: typeof fields.labels === "string" && fields.labels !== "" ? fields.labels.split(",") : [],
          assignees: Array.isArray(fields.assignee_ids) ? fields.assignee_ids.filter((id): id is number => typeof id === "number" && person(id) !== undefined) : [],
          author: user,
        };
        issues.set(iid, made);
        return answer(201, wire(made));
      }
      const award = /^\/issues\/(\d+)(?:\/notes\/(\d+))?\/award_emoji(?:\/(\d+))?$/.exec(rest);
      const awarded = award ? issues.get(Number(award[1])) : undefined;
      if (award && awarded) {
        const note = award[2] === undefined ? undefined : Number(award[2]);
        if (note !== undefined && !(awarded.notes ?? []).some((candidate) => candidate.id === note)) return answer(404, { message: "404 Not found" });
        const here = awards.filter((row) => row.iid === awarded.iid && row.note === note);
        if (method === "GET" && award[3] === undefined) return answer(200, paged(here).map(awardRow));
        if (method === "POST" && award[3] === undefined) {
          const name = query.name ?? "";
          if (name === "" || here.some((row) => row.name === name && row.user === user)) return answer(404, { message: "404 Award Emoji Name has already been taken" });
          const row = { id: nextAward++, iid: awarded.iid, ...(note === undefined ? {} : { note }), name, user };
          awards.push(row);
          return answer(201, awardRow(row));
        }
        if (method === "DELETE" && award[3] !== undefined) {
          const at = awards.findIndex((row) => row.id === Number(award[3]) && row.iid === awarded.iid && row.note === note && row.user === user);
          if (at < 0) return answer(404, { message: "404 Not found" });
          awards.splice(at, 1);
          return answer(204, undefined);
        }
      }
      const match = /^\/issues\/(\d+)(\/notes|\/resource_state_events)?$/.exec(rest);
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
        if (method === "GET" && sub === "/resource_state_events") return answer(200, paged(stateEvents.get(issue.iid) ?? []));
        if (method === "POST" && sub === "/notes") {
          const text = object(body).body;
          const id = Math.max(100, ...[...issues.values()].flatMap((stored) => (stored.notes ?? []).map((note) => note.id))) + 1;
          (issue.notes ??= []).push({ id, body: typeof text === "string" ? text : "", user });
          return answer(201, { id, body: text, author: { username: user }, system: false, created_at: LATER });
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
            recordStateEvent(issue.iid, "closed");
          }
          if (patch.state_event === "reopen") {
            issue.state = "opened";
            closedAt.delete(issue.iid);
            recordStateEvent(issue.iid, "reopened");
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
    user,
    awards: (iid, note) =>
      awards.filter((row) => row.iid === iid && row.note === note).map(({ id: _id, ...row }) => ({ ...row })),
    failWrites: (status, options) => {
      failing = status === null ? null : { status, ...(options?.retryAfter === undefined ? {} : { retryAfter: options.retryAfter }) };
    },
    failListPage: (page, status = 500) => {
      failingPage = page === null ? null : { page, status };
    },
    holdListPage: (page) => {
      let release = () => {};
      holds.set(page, new Promise<void>((done) => { release = done; }));
      return () => {
        holds.delete(page);
        release();
      };
    },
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
