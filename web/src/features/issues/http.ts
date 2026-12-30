import { ApiFailure, request } from "../../api/client";
import type { CommentIssue } from "../../generated/CommentIssue";
import type { CreateIssue } from "../../generated/CreateIssue";
import type { DismissIssueMatch } from "../../generated/DismissIssueMatch";
import type { IssueKey } from "../../generated/IssueKey";
import type { IssueWatch } from "../../generated/IssueWatch";
import type { IssueSetStateInput } from "../../generated/IssueSetStateInput";
import type { IssueUpdateInput as WireUpdate } from "../../generated/IssueUpdateInput";
import type { ProjectIssueBindingRead } from "../../generated/ProjectIssueBindingRead";
import type { ReactIssue } from "../../generated/ReactIssue";
import type { SetProjectIssueTracker } from "../../generated/SetProjectIssueTracker";
import type { StartIssueThread } from "../../generated/StartIssueThread";
import type {
  CreateIssueInput, IssueDetail, IssueFind, IssueList, IssueListFailure, IssueMatchResult, IssueQuery, IssueRef, IssueTarget, IssuesApi, ThreadDraft, TrackerKind, TrackerRow, TrackerScopes,
} from "./contract";
import { assigneeIdsProblem, commentProblem, createProblem, readCandidates, readComment, readDetail, readTemplates, routeAbsent, updateProblem } from "./model/edit";

/**
 * The HTTP client behind `IssuesApi`: one function per route in docs/issues.md, through the app's own `request`, which adds the
 * bearer token and, for a Person-class route, the person key (`PENDING_PERSON_ROUTES` in `web/src/api/personKey.ts`).
 *
 * - Every value in a path is encoded as ONE segment, and every issue is named in the query, never in the path.
 * - A token goes only in the JSON body of the connect route: never in a path, a query, a header or a log. This module keeps no
 *   copy of it and puts none in an error.
 * - A `404` from `GET /api/issues/trackers` means the Issues flag is off: that read answers `null`, and the caller hides Issues.
 *
 * The Issue writes (`update`, `state`) and `candidates` are built for all five trackers (docs/issues.md, "Issue writes and list
 * controls"): the client calls them only when the service has said it offers them (`offers`, and `IssueDetail.states` for a state
 * change), and a write that answers "not offered" is never read as a success. What says that is exactly what `routeAbsent` reads
 * (`edit.ts`), which is not every `404`: a `405`, a `404` whose code is not `not_found`, or the SPA fallback's own `404 not_found`
 * whose message is `NO_SUCH_ROUTE`. A route's own `404 not_found` is its answer about the issue it was asked for, and any other
 * status is its answer about the request, so neither means the route is absent. These ran through a real service against stand-in
 * trackers, never against a real one.
 */

const segment = encodeURIComponent;

const asArray = <T,>(value: unknown): T[] => (Array.isArray(value) ? (value as T[]) : []);

function target(issue: IssueTarget): URLSearchParams {
  return new URLSearchParams({ tracker: issue.tracker, scope: issue.scope, key: issue.key });
}

function matchFeatureAbsent(failure: unknown): boolean {
  if (!(failure instanceof ApiFailure)) return false;
  if (routeAbsent(failure.status, failure.code, failure.message)) return true;
  return failure.status === 404 && (
    failure.message === "issue_matching not found" ||
    failure.message === "issues not found" ||
    failure.message === "Not found."
  );
}

/**
 * The body the service reads for a link or a start: the three fields that name the issue, and nothing else of ours. Every body
 * this module builds is checked against the type generated from the service (`satisfies`), so a field the service renamed or
 * made required stops the type check here instead of reaching a person as a refused write.
 */
const named = (issue: IssueTarget): IssueKey => ({ tracker: issue.tracker, scope: issue.scope, key: issue.key });

/** The most the `cursors` query value may hold once encoded (docs/issues.md, "Paging"). */
export const CURSORS_LIMIT = 4096;

/** `cursors` as the service reads it: the object as JSON, then URL-encoded. `null` when there is nothing to send; a value over the limit is refused here, not sent. */
function cursorsValue(cursors: Record<string, string> | undefined): string | null {
  if (!cursors || Object.keys(cursors).length === 0) return null;
  const value = encodeURIComponent(JSON.stringify(cursors));
  if (value.length > CURSORS_LIMIT) throw new Error("That is too many pages to ask for at once. Refresh the list instead.");
  return value;
}

function listQuery(query: IssueQuery, cursors?: Record<string, string>): string {
  const params = new URLSearchParams();
  if (query.tracker !== null) params.set("tracker", query.tracker);
  params.set("state", query.state);
  for (const label of query.labels) params.append("label", label);
  if (query.assignee !== "any") params.set("assignee", query.assignee);
  if (query.text !== "") params.set("q", query.text);
  if (query.sort !== undefined) params.set("sort", query.sort);
  const paged = cursorsValue(cursors);
  return paged === null ? params.toString() : `${params.toString()}&cursors=${paged}`;
}

export function createHttpIssuesApi(): IssuesApi {
  return {
    trackers: async (signal) => {
      try {
        const rows = await request<unknown>("GET", "/api/issues/trackers", undefined, signal);
        // Anything but a list is not this service's answer: the same as a service that does not report issues.
        return Array.isArray(rows) ? (rows as TrackerRow[]) : null;
      } catch (failure) {
        if (failure instanceof ApiFailure && failure.status === 404) return null;
        throw failure;
      }
    },
    list: async (query, signal, cursors): Promise<IssueList> => {
      const body = await request<Partial<IssueList>>("GET", `/api/issues?${listQuery(query, cursors)}`, undefined, signal);
      return { issues: asArray(body?.issues), counts: body?.counts ?? null, failed: asArray(body?.failed), next_cursors: body?.next_cursors ?? {} };
    },
    get: async (issue, signal): Promise<IssueDetail> => readDetail(await request<IssueDetail>("GET", `/api/issues/item?${target(issue)}`, undefined, signal)),
    links: async (signal) => (await request<Record<string, IssueRef[]> | undefined>("GET", "/api/issues/links", undefined, signal)) ?? {},
    find: async (input, signal) => asArray<IssueRef>(await request<unknown>("GET", `/api/issues/find?${new URLSearchParams({ q: input })}`, undefined, signal)),
    search: async (input, signal) => {
      const body = await request<unknown>("GET", `/api/issues/find?${new URLSearchParams({ q: input, detail: "1" })}`, undefined, signal);
      if (Array.isArray(body)) return { issues: body as IssueRef[], failed: [] };
      const answer = (body ?? {}) as Partial<IssueFind>;
      return { issues: asArray<IssueRef>(answer.issues), failed: asArray<IssueListFailure>(answer.failed) };
    },
    draft: (issue, signal) => request<ThreadDraft>("GET", `/api/issues/draft?${target(issue)}`, undefined, signal),
    link: (threadId, issue) => request<void>("POST", `/api/threads/${segment(threadId)}/issue-links`, named(issue)),
    unlink: (threadId, issue) => request<void>("POST", `/api/threads/${segment(threadId)}/issue-links/remove`, named(issue)),
    listIssueWatches: async (threadId, signal) =>
      asArray<IssueWatch>(await request<unknown>("GET", `/api/threads/${segment(threadId)}/issue-watches`, undefined, signal)),
    watchIssue: (threadId, issue) => request<void>("POST", `/api/threads/${segment(threadId)}/issue-watches`, named(issue)),
    unwatchIssue: (threadId, issue) => request<void>("POST", `/api/threads/${segment(threadId)}/issue-watches/remove`, named(issue)),
    connect: (tracker: TrackerKind, input) => request<TrackerRow>("POST", `/api/issues/trackers/${segment(tracker)}/connect`, input),
    disconnect: (tracker: TrackerKind) => request<TrackerRow>("POST", `/api/issues/trackers/${segment(tracker)}/disconnect`),
    binding: async (projectId, signal) => {
      const body = await request<Partial<ProjectIssueBindingRead> | undefined>("GET", `/api/projects/${segment(projectId)}/issue-tracker`, undefined, signal);
      return body?.binding ?? null;
    },
    scopesOf: async (tracker, search, signal) => {
      const query = search ? `?${new URLSearchParams({ search })}` : "";
      const body = await request<Partial<TrackerScopes> | undefined>("GET", `/api/issues/trackers/${segment(tracker)}/scopes${query}`, undefined, signal);
      return { tracker, scopes: asArray<string>(body?.scopes), can_list: body?.can_list === true, truncated: body?.truncated === true };
    },
    bind: async (projectId, tracker, scope) => {
      await request<unknown>("POST", `/api/projects/${segment(projectId)}/issue-tracker`, (tracker === null ? { tracker: null } : { tracker, scope }) satisfies SetProjectIssueTracker);
    },
    startThread: (issue, input) => request("POST", "/api/issues/start-thread", { ...named(issue), message: input.message, project_id: input.project_id } satisfies StartIssueThread),
    // A read that changes nothing: with no query the route can only answer 400 or 409 when it exists, and a 405, a 404 whose code
    // is not `not_found`, or the SPA fallback's own 404 `not_found` (its message is `NO_SUCH_ROUTE`) says it does not (#1530).
    offers: async (signal) => {
      try {
        await request<unknown>("GET", "/api/issues/candidates", undefined, signal);
        return true;
      } catch (failure) {
        if (failure instanceof ApiFailure && failure.status > 0) return !routeAbsent(failure.status, failure.code, failure.message);
        throw failure;
      }
    },
    candidates: async (issue, signal) => {
      const body = await request<unknown>("GET", `/api/issues/candidates?${new URLSearchParams({ tracker: issue.tracker, scope: issue.scope })}`, undefined, signal);
      return readCandidates(body);
    },
    update: async (issue, input, candidates) => {
      // Over a limit, empty, an id this tracker cannot take, or one it cannot tell from a same-named person's: refused here,
      // before anything is sent. Only the fields present are written.
      const problem = updateProblem(input) ?? assigneeIdsProblem(issue.tracker, input.assignees ?? [], candidates);
      if (problem) throw new Error(problem);
      // Typed against the generated shape, so a field removed or renamed there fails `tsc` (a spread skips excess-property checks).
      const fields: Pick<WireUpdate, "title" | "body" | "labels" | "assignees"> = {
        ...(input.title !== undefined ? { title: input.title } : {}),
        ...(input.body !== undefined ? { body: input.body } : {}),
        ...(input.labels !== undefined ? { labels: input.labels } : {}),
        ...(input.assignees !== undefined ? { assignees: input.assignees } : {}),
      };
      return readDetail(await request<IssueDetail>("POST", "/api/issues/item/update", { ...named(issue), ...fields } satisfies WireUpdate));
    },
    setState: async (issue, state) => {
      const closeReason: Pick<IssueSetStateInput, "close_reason"> = state.close_reason ? { close_reason: state.close_reason } : {};
      return readDetail(await request<IssueDetail>("POST", "/api/issues/item/state", { ...named(issue), state: state.name, ...closeReason } satisfies IssueSetStateInput));
    },
    comment: async (issue, body) => {
      // Blank or over a limit: refused here, before anything is sent.
      const problem = commentProblem(body);
      if (problem) throw new Error(problem);
      return readComment(await request<unknown>("POST", "/api/issues/item/comment", { ...named(issue), body } satisfies CommentIssue));
    },
    templates: async (target, signal) => {
      const query = new URLSearchParams({ tracker: target.tracker, scope: target.scope });
      return readTemplates(await request<unknown>("GET", `/api/issues/templates?${query}`, undefined, signal));
    },
    create: async (input: CreateIssueInput, candidates) => {
      // Over a limit, a title that is not one line, an id this tracker cannot take, or one it cannot tell from a same-named
      // person's: refused here, before anything is sent. One call creates one issue.
      const problem = createProblem(input) ?? assigneeIdsProblem(input.tracker, input.assignees ?? [], candidates);
      if (problem) throw new Error(problem);
      const optional: Pick<CreateIssue, "body" | "template" | "project_id"> = {
        ...(input.body !== undefined ? { body: input.body } : {}),
        ...(input.template !== undefined ? { template: input.template } : {}),
        ...(input.project_id !== undefined ? { project_id: input.project_id } : {}),
      };
      const body = {
        tracker: input.tracker, scope: input.scope, title: input.title, labels: input.labels ?? [], assignees: input.assignees ?? [],
        ...optional,
      } satisfies CreateIssue;
      return readDetail(await request<IssueDetail>("POST", "/api/issues/item/create", body));
    },
    react: async (issue, reaction, on) => readDetail(await request<IssueDetail>("POST", "/api/issues/item/react", { ...named(issue), reaction, on } satisfies ReactIssue)),
    matches: async (issue, signal) => {
      try {
        return await request<IssueMatchResult>("GET", `/api/issues/matches?${target(issue)}`, undefined, signal);
      } catch (failure) {
        if (matchFeatureAbsent(failure)) return null;
        throw failure;
      }
    },
    dismissMatch: (source, candidate) =>
      request<void>("POST", "/api/issues/matches/dismiss", { source: named(source), candidate: named(candidate) } satisfies DismissIssueMatch),
    undismissMatch: (source, candidate) =>
      request<void>("POST", "/api/issues/matches/undismiss", { source: named(source), candidate: named(candidate) } satisfies DismissIssueMatch),
  };
}

/**
 * The client the app starts with. It asks `trackers()` first and stays out of the way until the service says it reports issues:
 * a `404` (the flag is off, or the routes do not exist) is "nothing", cached for the life of the page, and every other read then
 * answers empty without a request and every write is refused, so no screen draws and no error shows. A reply that is not a 404
 * turns the real client on.
 */
export function createLiveIssuesApi(http: IssuesApi = createHttpIssuesApi()): IssuesApi {
  let seen: "unknown" | "absent" | "present" = "unknown";
  let probe: Promise<void> | null = null;
  let offered: boolean | null = null;
  const trackers: IssuesApi["trackers"] = async (signal) => {
    if (seen === "absent") return null;
    const rows = await http.trackers(signal);
    seen = rows === null ? "absent" : "present";
    return rows;
  };
  /** Whether the real client is on. One probe is shared; a network failure asks again next time and counts as not on for now. */
  const present = async (): Promise<boolean> => {
    if (seen === "unknown") {
      probe ??= trackers().then(() => undefined, () => undefined).finally(() => { probe = null; });
      await probe;
    }
    return seen === "present";
  };
  const quiet = <A extends unknown[], R>(call: (...args: A) => Promise<R>, empty: R) =>
    async (...args: A): Promise<R> => ((await present()) ? call(...args) : empty);
  const strict = <A extends unknown[], R>(call: (...args: A) => Promise<R>) =>
    async (...args: A): Promise<R> => {
      if (!(await present())) throw new Error("Issues are not reported by this service.");
      return call(...args);
    };
  return {
    trackers,
    list: quiet(http.list, { issues: [], counts: null, failed: [], next_cursors: {} }),
    get: strict(http.get),
    links: quiet(http.links, {}),
    find: quiet(http.find, []),
    search: quiet(http.search, { issues: [], failed: [] }),
    draft: strict(http.draft),
    link: strict(http.link),
    unlink: strict(http.unlink),
    listIssueWatches: quiet(http.listIssueWatches, []),
    watchIssue: strict(http.watchIssue),
    unwatchIssue: strict(http.unwatchIssue),
    connect: strict(http.connect),
    disconnect: strict(http.disconnect),
    startThread: strict(http.startThread),
    binding: quiet(http.binding, null),
    scopesOf: strict(http.scopesOf),
    bind: strict(http.bind),
    // A 404 or 405 from the first probe is cached as "not offered" for the life of the page; a network failure asks again next time.
    offers: async (signal) => {
      if (offered !== null) return offered;
      if (!(await present())) return false;
      try {
        offered = await http.offers(signal);
      } catch {
        return false;
      }
      return offered;
    },
    candidates: strict(http.candidates),
    update: strict(http.update),
    setState: strict(http.setState),
    comment: strict(http.comment),
    templates: quiet(http.templates, []),
    create: strict(http.create),
    react: strict(http.react),
    matches: quiet(http.matches, null),
    dismissMatch: strict(http.dismissMatch),
    undismissMatch: strict(http.undismissMatch),
  };
}
