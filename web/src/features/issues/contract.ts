/**
 * The issues the tracker screens read and the writes they make, as docs/issues.md defines them (Eng 4, PR #922).
 *
 * Hand-written from that doc. The Rust types in `orbyn-contracts` and their generated types are committed; this client keeps
 * the shapes it reads by hand so `http.ts` can keep only the fields the screens use, and takes `PullChecks` from the generated
 * wire type. Field names follow the T3 Code issue schema (MIT, 9168ca73d, names only, no code copied) in snake_case.
 *
 * Nothing here can carry a secret on the way in except `TrackerConnectInput.token`, which goes outward once, in the JSON body of
 * the connect route. No shape has a field for a token on the way out. Titles, bodies, labels and names are the tracker's text and
 * are untrusted: render them as text only.
 */
import type { IssueActivity } from "../../generated/IssueActivity";
import type { TrackerRow } from "../../generated/TrackerRow";
import type { IssueState } from "../../generated/IssueState";
import type { IssueActor } from "../../generated/IssueActor";
import type { IssueLabel } from "../../generated/IssueLabel";
import type { IssueSummary } from "../../generated/IssueSummary";
import type { IssueComment } from "../../generated/IssueComment";
import type { IssueReactionCount } from "../../generated/IssueReactionCount";
import type { IssueReaction } from "../../generated/IssueReaction";
import type { IssueTemplate } from "../../generated/IssueTemplate";
import type { IssueLinkedPull as LinkedPullRequest } from "../../generated/IssueLinkedPull";
import type { IssueRef } from "../../generated/IssueRef";
import type { IssueCandidates } from "../../generated/IssueCandidates";
import type { IssueDraft as ThreadDraft } from "../../generated/IssueDraft";
import type { IssueList } from "../../generated/IssueList";
import type { IssueFind } from "../../generated/IssueFind";
import type { IssueListFailure } from "../../generated/IssueListFailure";
import type { ProjectIssueBinding } from "../../generated/ProjectIssueBinding";
import type { TrackerScopes } from "../../generated/TrackerScopes";
import type { IssueWatch } from "../../generated/IssueWatch";
import type { DismissIssueMatch } from "../../generated/DismissIssueMatch";
import type { IssueMatchCandidate } from "../../generated/IssueMatchCandidate";
import type { IssueMatchConfidence } from "../../generated/IssueMatchConfidence";
import type { IssueMatchCoverage } from "../../generated/IssueMatchCoverage";
import type { IssueMatchCoverageStatus } from "../../generated/IssueMatchCoverageStatus";
import type { IssueMatchResult } from "../../generated/IssueMatchResult";
import type { IssueMatchSignal } from "../../generated/IssueMatchSignal";
import type { IssueMatchSignalKind } from "../../generated/IssueMatchSignalKind";

// Where the generated type is the same type (the drift test keeps it so), the contract re-exports it rather than declaring it again.
export type { IssueActor, IssueCandidates, IssueComment, IssueLabel, IssueList, IssueReaction, IssueReactionCount, IssueRef, IssueState, IssueSummary, IssueTemplate, IssueWatch, TrackerRow, LinkedPullRequest, ThreadDraft };
export type { IssueFind, IssueListFailure };
export type { DismissIssueMatch, IssueMatchCandidate, IssueMatchConfidence, IssueMatchCoverage, IssueMatchCoverageStatus, IssueMatchResult, IssueMatchSignal, IssueMatchSignalKind };
export const TRACKER_KINDS = ["github", "gitlab", "azure_devops", "forgejo", "linear"] as const;
export type TrackerKind = (typeof TRACKER_KINDS)[number];

/**
 * Where a tracker stands, worked out from its row alone (`trackerStatus` in model.ts): `signed_in` is GitHub through the person's
 * own `gh` sign-in, `saved` is a connection with its token in the keychain, `attention` is a stored connection that is not working
 * (the row says why in `detail`), `not_connected` is the rest. The service sends none of these words.
 */
export type TrackerStatus = "signed_in" | "saved" | "attention" | "not_connected";

/**
 * The body of the connect route: the host where the tracker needs one (`https://` only: the service refuses anything else), a scope
 * when the person names one, and the token, once. `token` is absent for GitHub. Nothing answers with any token.
 */
export interface TrackerConnectInput {
  host?: string;
  scope?: string;
  token?: string;
}

export interface IssueDetail extends IssueSummary {
  body: string;
  /** The first 50, oldest first; never more in the beta. */
  comments: IssueComment[];
  /**
   * The issue's own state changes as its tracker's timeline reports them, oldest first (docs/issues.md). Absent when the
   * tracker reports no timeline or the read did not answer: unknown, never "nothing happened".
   */
  activity?: IssueActivity[];
  /** What the tracker reports of its own accord; `[]` for a tracker that does not report them. */
  linked_pull_requests: LinkedPullRequest[];
  /** The ids of the threads that link this issue. */
  linked_threads: string[];
  /**
   * The states this issue can move to, in the tracker's own words and order (docs/issues.md, "Issue writes and list controls").
   * Absent: the service does not offer a state change, and the State row shows the state with a Planned note. `[]`: it does, but
   * this tracker has no state to offer. The real client keeps only well-formed entries.
   */
  states?: IssueState[];
  /**
   * The reactions on the issue in the tracker's own words, absent or `null` when the tracker does not report them. A plain detail
   * read carries none, so the bar is only as fresh as the last write; a write answer carries the counts the tracker reports.
   */
  reactions?: IssueReactionCount[] | null;
}

/**
 * The body of `POST /api/issues/item/create` (docs/issues.md, "Create, comment, react, templates and project binding").
 * `title` is one line of 1 to 256 characters and `body` at most 64 KiB, both the person's own text; `labels` are names (at most
 * 50), `assignees` the `id`s a candidate gives (at most 25), and `template` the id of one template the templates read answered.
 */
export interface CreateIssueInput {
  tracker: TrackerKind;
  scope: string;
  title: string;
  body?: string;
  labels?: string[];
  assignees?: string[];
  template?: string;
  project_id?: string;
}

/** The three fields that name one issue: a key is unique only within a tracker's scope. */
export type IssueTarget = Pick<IssueRef, "tracker" | "scope" | "key">;

/**
 * One person a candidates read gave: the `login` a picker draws a row by, and the `id` a write takes. On Linear the login is the
 * display name a read reports (`crates/orbyn-core/src/issues/linear_edit.rs`, `candidates`), so two of these can carry one login.
 */
export type IssuePerson = IssueCandidates["assignees"][number];

/** The newest first by that date; `updated` is the service's default. */
export type IssueSort = "updated" | "created";

/** The filters are state, label, assignee and search, and nothing else; `sort` is how the list is ordered, not a filter. */
export interface IssueQuery {
  /** `null` is every connected tracker. */
  tracker: TrackerKind | null;
  state: "open" | "closed" | "all";
  labels: string[];
  assignee: "any" | "me" | "none";
  text: string;
  /** Absent: the service's own order (`updated`). Sent only when the person chose one. */
  sort?: IssueSort;
}

/**
 * The body of `POST /api/issues/item/update`: only the fields present are written; `labels` and `assignees` are the whole new set.
 * `labels` are names; `assignees` are the candidates' `id`s (docs/issues.md: "`id` is how the tracker addresses the person on a write").
 * The client refuses a title over 256 characters or with a line break, a body over 64 KiB, more than 50 labels, more than 25
 * assignees, and a body with none of the four, before anything is sent.
 */
export interface IssueUpdateInput {
  title?: string;
  body?: string;
  labels?: string[];
  assignees?: string[];
}

export interface StartThreadInput {
  /** The first message, already edited by the person. */
  message: string;
  project_id: string;
}

/** The thread the service created and linked; the same `Thread` the rest of the app holds. */
export type StartedThread = import("../../api/types").Thread;

/**
 * Every call is a route in docs/issues.md. Every write is Person-class: its route is in `PERSON_ROUTES` or, until `routes.json`
 * lists it (`update`, `setState`), `PENDING_PERSON_ROUTES` in `web/src/api/personKey.ts`, so the key goes with it.
 */
export interface IssuesApi {
  /** `null` is "this service does not report issues" (the Issues flag is off, a 404): the screens hide and no other call is made. */
  trackers(signal?: AbortSignal): Promise<TrackerRow[] | null>;
  /**
   * `cursors` is a `next_cursors` the previous answer gave, for the next page of those scopes only, with the same query. The
   * client sends it once, as JSON then URL-encoded, at most 4 KiB; a larger value is refused before anything is sent. A cursor is
   * opaque: the page never builds or edits one.
   */
  list(query: IssueQuery, signal?: AbortSignal, cursors?: Record<string, string>): Promise<IssueList>;
  get(issue: IssueTarget, signal?: AbortSignal): Promise<IssueDetail>;
  /** Every thread's linked issues, by thread id, oldest link first. One read for the chip, the rows and the detail card. */
  links(signal?: AbortSignal): Promise<Record<string, IssueRef[]>>;
  /** A number, words or a pasted issue link, searched over the connected trackers. Empty when nothing matches; empty input lists the latest. */
  find(input: string, signal?: AbortSignal): Promise<IssueRef[]>;
  /** `find`, with each tracker that did not answer while others did (`detail=1`). A service that answers the plain list has none failed. */
  search(input: string, signal?: AbortSignal): Promise<IssueFind>;
  /** The first message for a thread started from this issue, framed so the issue's text is data. The person sees and edits it; nothing is written. */
  draft(issue: IssueTarget, signal?: AbortSignal): Promise<ThreadDraft>;
  /** One write per call: adds the link. An issue the tracker does not have is a 404 `not_found`. */
  link(threadId: string, issue: IssueTarget): Promise<void>;
  /** One write per call: removes the link from this thread only. The issue is untouched. */
  unlink(threadId: string, issue: IssueTarget): Promise<void>;
  /** Active issue watches on this thread (`GET /api/threads/{id}/issue-watches`). */
  listIssueWatches(threadId: string, signal?: AbortSignal): Promise<IssueWatch[]>;
  /** Start watching an issue on this thread (`POST /api/threads/{id}/issue-watches`). */
  watchIssue(threadId: string, issue: IssueTarget): Promise<void>;
  /** Stop watching an issue on this thread (`POST /api/threads/{id}/issue-watches/remove`). */
  unwatchIssue(threadId: string, issue: IssueTarget): Promise<void>;
  /**
   * WRITE-ONLY. One write per call: connects the tracker (the service keeps the token in the keychain) and answers with its row, which
   * has no token in it. No call reads a token back. GitHub takes none. This is the one place a secret crosses the contract, and only
   * outward, in the JSON body and never in the path or query: the argument is passed once, never stored, echoed, logged or read back.
   */
  connect(tracker: TrackerKind, input: TrackerConnectInput): Promise<TrackerRow>;
  /** One write per call: removes the host, scopes and keychain token, and answers with the tracker's row. */
  disconnect(tracker: TrackerKind): Promise<TrackerRow>;
  /** One write per call: creates the thread, links it to the issue and queues `message`, and answers with the thread. */
  startThread(issue: IssueTarget, input: StartThreadInput): Promise<StartedThread>;
  /**
   * Whether the service offers the Issue writes and the sort (docs/issues.md, "Issue writes and list controls"): `update`,
   * `candidates` and `sort`. The live client asks once with a read that changes nothing, and a 404 or 405 is "not offered"; until it
   * is known the answer is `false`, and the controls stay Planned. A State change is discovered per issue, by `IssueDetail.states`.
   */
  offers(signal?: AbortSignal): Promise<boolean>;
  /** The labels and people a picker can offer for this tracker and scope. Read when a picker opens, never with the issue. */
  candidates(target: Pick<IssueTarget, "tracker" | "scope">, signal?: AbortSignal): Promise<IssueCandidates>;
  /**
   * One write per call, Person-class: `POST /api/issues/item/update`. Answers the updated issue. `candidates` is the people list
   * the choice was resolved from, when the caller has read it: the wire body checks each id against it, so an id it cannot tell
   * from a same-named person's is refused rather than sent (`assigneeIdsProblem`).
   */
  update(issue: IssueTarget, input: IssueUpdateInput, candidates?: readonly IssuePerson[]): Promise<IssueDetail>;
  /** One write per call, Person-class: `POST /api/issues/item/state`, `state` (plus `close_reason` when the entry has one) one of the issue's `states`. Answers the updated issue. */
  setState(issue: IssueTarget, state: IssueState): Promise<IssueDetail>;
  /**
   * One write per call, Person-class: `POST /api/issues/item/comment` with `{ tracker, scope, key, body }`. `body` is the
   * person's own text, 1 to 64 KiB and not blank; the client refuses anything else before sending. Answers the comment the
   * tracker stored, which the issue page appends to its comments.
   */
  comment(issue: IssueTarget, body: string): Promise<IssueComment>;
  /** The tracker's own issue templates for this scope, a read (no person key). A tracker with none answers `[]`, never a 404. */
  templates(target: Pick<IssueTarget, "tracker" | "scope">, signal?: AbortSignal): Promise<IssueTemplate[]>;
  /**
   * One write per call, Person-class: `POST /api/issues/item/create`. One call creates one issue, and nothing here retries it:
   * a timeout answers `tracker_unavailable` with the issue possibly created, and the caller re-reads the list instead. Answers
   * the stored issue. `candidates`, when the caller has read it, is the people list the assignees were resolved from: the wire
   * body checks each id against it, as `update` does.
   */
  create(input: CreateIssueInput, candidates?: readonly IssuePerson[]): Promise<IssueDetail>;
  /**
   * One write per call, Person-class: `POST /api/issues/item/react`, adding (`on: true`) or taking back (`on: false`) one of
   * the eight reactions on the issue itself. Answers the issue with the counts the tracker reports.
   */
  react(issue: IssueTarget, reaction: IssueReaction, on: boolean): Promise<IssueDetail>;
  /** The tracker and scope a project's issues come from, or `null` when none is bound (`GET /api/projects/{id}/issue-tracker`, stored state only). */
  binding(projectId: string, signal?: AbortSignal): Promise<ProjectIssueBinding | null>;
  /** The scopes a binding may name for this connection, at most 100, narrowed by `search` (`GET /api/issues/trackers/{tracker}/scopes`). `can_list: false` means type it. */
  scopesOf(tracker: TrackerKind, search?: string, signal?: AbortSignal): Promise<TrackerScopes>;
  /** One write per call, Person-class: binds the project to one scope of a connected tracker, or unbinds it with `scope: null`. A scope outside the connection is a 400 `That scope is not part of this connection.` */
  bind(projectId: string, tracker: TrackerKind | null, scope?: string): Promise<void>;
  /** On-demand related investigations (`GET /api/issues/matches`). `null` when issue matching is not offered (404). */
  matches(target: IssueTarget, signal?: AbortSignal): Promise<IssueMatchResult | null>;
  /** Local-only dismissal of a match pair (`POST /api/issues/matches/dismiss`), Person-class, zero tracker writes. */
  dismissMatch(source: IssueTarget, candidate: IssueTarget): Promise<void>;
  /** Restores a locally dismissed match pair (`POST /api/issues/matches/undismiss`), Person-class, zero tracker writes. */
  undismissMatch(source: IssueTarget, candidate: IssueTarget): Promise<void>;
}

export type { ProjectIssueBinding, TrackerScopes };

export const TRACKER_NAMES: Record<TrackerKind, string> = {
  github: "GitHub",
  gitlab: "GitLab",
  azure_devops: "Azure DevOps",
  forgejo: "Forgejo",
  linear: "Linear",
};

/** What a tracker's host field is asked for, and the placeholder, by tracker. GitHub and Linear have none (Linear's host is fixed). The service takes `https://` hosts only; a bare name is sent with `https://` in front. */
export const TRACKER_ADDRESS: Partial<Record<TrackerKind, { label: string; initial: string; hint: string; title: string }>> = {
  gitlab: { label: "GitLab address", initial: "gitlab.com", hint: "Leave gitlab.com, or enter your own server, for example gitlab.example.com.", title: "GitLab API token" },
  forgejo: { label: "Forgejo address", initial: "", hint: "Your own Forgejo server, or codeberg.org.", title: "Forgejo address and token" },
  azure_devops: { label: "Organisation URL", initial: "", hint: "The address of your organisation, as dev.azure.com/name.", title: "Azure DevOps organisation and token" },
};
