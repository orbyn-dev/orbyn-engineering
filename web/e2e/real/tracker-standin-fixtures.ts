/**
 * Fixture model and the pure JSON shapes the Linear and Azure DevOps stand-ins answer with.
 *
 * The request shapes these answer are defined by crates/orbyn-core/src/issues/linear.rs (GraphQL reads and
 * writes), linear_edit.rs (edit, state and candidates queries), azure.rs (WIQL, work items, comments, states,
 * create/comment/react) and azure_edit.rs (PATCH, tags, teams and members). The host override is in
 * crates/orbyn-core/src/issues/host.rs. The shapes follow the fixtures in linear_tests.rs,
 * linear_edit_tests.rs, azure_tests.rs and azure_edit_tests.rs, and docs/issues.md "Linear as built" and
 * "Azure DevOps as built".
 */

import { randomUUID } from "node:crypto";

export const LINEAR_STANDIN_TOKEN = "e2e-linear-token";
export const AZURE_STANDIN_TOKEN = "e2e-azure-token";

/** One request the service made. The token itself is never recorded. */
export interface RecordedRequest {
  method: string;
  path: string;
  query: Record<string, string>;
  /** GraphQL operation name (or first field) for Linear; absent for Azure's REST calls. */
  operation?: string;
  /** Linear only: the GraphQL variables exactly as the service sent them (never the token, which is a header). */
  variables?: Record<string, unknown>;
  authorized: boolean;
}

export interface StandInServer {
  origin: string;
  requests: RecordedRequest[];
  stop(): Promise<void>;
  token: string;
}

export interface StandInComment {
  id: string;
  body: string;
  author: string;
  createdAt: string;
  reactions?: StandInReaction[];
}

export interface StandInReaction {
  id: string;
  emoji: string;
  userId: string;
}

export interface StandInMember {
  /** Linear user id; Azure DevOps identity id. */
  id: string;
  /** Linear `name`; Azure DevOps `uniqueName`. */
  login: string;
  /** Linear `displayName`; Azure DevOps `displayName`. */
  name: string;
}

export interface LinearStateFixture {
  id: string;
  name: string;
  /** Linear workflow state type: triage, backlog, unstarted, started, completed, canceled or duplicate. */
  type: string;
}

export interface LinearLabelFixture {
  id: string;
  name: string;
  color?: string | null;
  /** The team the label belongs to; null is a workspace label Linear offers in every team. */
  teamKey?: string | null;
}

export interface LinearTemplateFixture {
  id: string;
  name: string;
  description?: string;
  content?: string;
  type?: string;
  hasFormFields?: boolean;
  templateData?: { labelIds?: string[] };
}

export interface LinearIssueFixture {
  /** Linear's internal id; a UUID so a detail read by id works too. */
  id: string;
  /** The identifier Linear shows, such as ENG-1. */
  key: string;
  title: string;
  body: string;
  /** A name from `state.states`. */
  state: string;
  labels: string[];
  /** A member id (or login/name); null or absent is unassigned. */
  assignee?: string | null;
  /** A member id (or login/name); null is Linear's deleted-user shape. */
  author?: string | null;
  createdAt: string;
  updatedAt: string;
  /** The tracker's completedAt/canceledAt, when the state is closed. */
  closedAt?: string | null;
  url?: string;
  comments: StandInComment[];
  reactions?: StandInReaction[];
  /** The stored issue carries more than 100 labels, so Linear says another page exists (the edit path refuses it). */
  moreLabels?: boolean;
}

export interface LinearStandInState {
  teamKey: string;
  /** Every team key `OrbynTeams` lists, in order. Absent: just `teamKey`. */
  teamKeys?: string[];
  teamId: string;
  teamName: string;
  /** The account the key belongs to; Linear's `viewer.id` and `assignee=me`. */
  viewerId: string;
  states: LinearStateFixture[];
  labels: LinearLabelFixture[];
  members: StandInMember[];
  issues: LinearIssueFixture[];
  templates?: LinearTemplateFixture[];
}

export interface AzureCommentFixture {
  /** Azure DevOps comment ids are numeric. */
  id: number;
  /** The comment's text (plain text or markdown), not HTML. */
  body: string;
  author: string;
  createdAt: string;
}

export interface AzureIssueFixture {
  id: number;
  title: string;
  /** `System.Description`, as Azure DevOps stores it: HTML, not plain text. */
  body: string;
  state: string;
  workItemType: string;
  labels: string[];
  /** A member id (or uniqueName); null or absent is unassigned. */
  assignee?: string | null;
  author?: string | null;
  createdAt: string;
  updatedAt: string;
  closedAt?: string | null;
  comments: AzureCommentFixture[];
}

export interface AzureStateFixture {
  name: string;
  /** Azure DevOps state category: Proposed, InProgress, Resolved, Completed, Removed or a custom one. */
  category: string;
}

export interface AzureTagFixture {
  id: string;
  name: string;
}

export interface AzureTeamFixture {
  id: string;
  name: string;
}

export interface AzureStandInState {
  org: string;
  /** The project; together with `org` this is the connection scope `org/project`. */
  project: string;
  /** The member `@Me` names. */
  viewerId: string;
  workItemTypes: string[];
  states: AzureStateFixture[];
  tags: AzureTagFixture[];
  teams: AzureTeamFixture[];
  members: StandInMember[];
  issues: AzureIssueFixture[];
}

export interface LinearStandInOptions {
  token?: string;
  /** The scope key the client must use; default ENG. */
  teamKey?: string;
  /** Replace the fixture's issues. */
  issues?: LinearIssueFixture[];
  /** Shallow overrides on the default fixture. */
  state?: Partial<LinearStandInState>;
}

export interface AzureStandInOptions {
  token?: string;
  org?: string;
  project?: string;
  /** Replace the fixture's issues. */
  issues?: AzureIssueFixture[];
  /** Shallow overrides on the default fixture. */
  state?: Partial<AzureStandInState>;
}

const LINEAR_UUID = (digit: string) => `${digit.repeat(8)}-${digit.repeat(4)}-4${digit.repeat(3)}-8${digit.repeat(3)}-${digit.repeat(12)}`;

/** The default Linear workspace: one team, ENG. */
export function defaultLinearState(): LinearStandInState {
  return {
    teamKey: "ENG",
    teamId: "team-eng",
    teamName: "Engineering",
    viewerId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
    members: [
      { id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", login: "ann", name: "Ann" },
      { id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", login: "bo", name: "Bo" },
      { id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc", login: "cy", name: "Cy" },
    ],
    states: [
      { id: "state-triage", name: "Triage", type: "triage" },
      { id: "state-backlog", name: "Backlog", type: "backlog" },
      { id: "state-todo", name: "Todo", type: "unstarted" },
      { id: "state-progress", name: "In Progress", type: "started" },
      { id: "state-review", name: "In Review", type: "started" },
      { id: "state-done", name: "Done", type: "completed" },
      { id: "state-canceled", name: "Canceled", type: "canceled" },
      { id: "state-duplicate", name: "Duplicate", type: "duplicate" },
    ],
    labels: [
      { id: "label-bug", name: "bug", color: "#d73a4a", teamKey: "ENG" },
      { id: "label-ui", name: "ui", color: "#1f6feb", teamKey: "ENG" },
      { id: "label-docs", name: "docs", color: "#6e7781", teamKey: "ENG" },
      { id: "label-shared", name: "shared", color: "#8250df", teamKey: null },
    ],
    issues: [
      {
        id: LINEAR_UUID("1"),
        key: "ENG-1",
        title: "Crash on start",
        body: "The app closes on launch after the update.",
        state: "In Progress",
        labels: ["bug"],
        assignee: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        author: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        createdAt: "2026-11-01T00:00:00Z",
        updatedAt: "2026-11-04T00:00:00Z",
        comments: [
          { id: "c1", body: "I can reproduce it on Windows.", author: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", createdAt: "2026-11-02T00:00:00Z" },
          { id: "c2", body: "A fix is on the way.", author: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", createdAt: "2026-11-03T00:00:00Z" },
        ],
        reactions: [{ id: "r1", emoji: "👍", userId: "cccccccc-cccc-4ccc-8ccc-cccccccccccc" }],
      },
      {
        id: LINEAR_UUID("2"),
        key: "ENG-2",
        title: "Add dark mode",
        body: "The settings page should follow the system theme.",
        state: "Todo",
        labels: ["ui", "shared"],
        assignee: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        author: "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
        createdAt: "2026-11-02T00:00:00Z",
        updatedAt: "2026-11-03T00:00:00Z",
        comments: [],
      },
      {
        id: LINEAR_UUID("3"),
        key: "ENG-3",
        title: "Update the docs",
        body: "Describe the new command in the getting-started guide.",
        state: "Done",
        labels: ["docs"],
        assignee: null,
        author: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        createdAt: "2026-10-28T00:00:00Z",
        updatedAt: "2026-11-05T00:00:00Z",
        closedAt: "2026-11-05T00:00:00Z",
        comments: [{ id: "c3", body: "The guide is updated.", author: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", createdAt: "2026-11-05T00:00:00Z" }],
      },
      {
        id: LINEAR_UUID("4"),
        key: "ENG-4",
        title: "Drop the old endpoint",
        body: "The compatibility endpoint is no longer called.",
        state: "Canceled",
        labels: ["bug", "ui"],
        assignee: null,
        author: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        createdAt: "2026-10-30T00:00:00Z",
        updatedAt: "2026-11-06T00:00:00Z",
        closedAt: "2026-11-06T00:00:00Z",
        comments: [],
      },
    ],
    templates: [],
  };
}

/** The default Azure DevOps project: acme/Orbyn. */
export function defaultAzureState(): AzureStandInState {
  return {
    org: "acme",
    project: "Orbyn",
    viewerId: "az-ann",
    workItemTypes: ["Bug", "Task", "Issue"],
    states: [
      { name: "New", category: "Proposed" },
      { name: "Active", category: "InProgress" },
      { name: "Resolved", category: "Resolved" },
      { name: "Closed", category: "Completed" },
    ],
    tags: [
      { id: "tag-bug", name: "bug" },
      { id: "tag-ui", name: "ui" },
      { id: "tag-docs", name: "docs" },
    ],
    teams: [{ id: "564e8204-a90b-4432-883b-d4363c6125ca", name: "Orbyn Team" }],
    members: [
      { id: "az-ann", login: "ann@example.test", name: "Ann" },
      { id: "az-bo", login: "bo@example.test", name: "Bo" },
    ],
    issues: [
      {
        id: 1,
        title: "Crash on start",
        body: "<p>The app closes on launch after the update.</p>",
        state: "Active",
        workItemType: "Bug",
        labels: ["bug"],
        assignee: "bo@example.test",
        author: "ann@example.test",
        createdAt: "2026-11-01T00:00:00Z",
        updatedAt: "2026-11-04T00:00:00Z",
        comments: [
          { id: 1, body: "I can reproduce it on Windows.", author: "bo@example.test", createdAt: "2026-11-02T00:00:00Z" },
          { id: 2, body: "A fix is on the way.", author: "ann@example.test", createdAt: "2026-11-03T00:00:00Z" },
        ],
      },
      {
        id: 2,
        title: "Add dark mode",
        body: "<p>The settings page should follow the system theme.</p>",
        state: "New",
        workItemType: "Bug",
        labels: ["ui"],
        assignee: "ann@example.test",
        author: "bo@example.test",
        createdAt: "2026-11-02T00:00:00Z",
        updatedAt: "2026-11-03T00:00:00Z",
        comments: [],
      },
      {
        id: 3,
        title: "Update the docs",
        body: "<p>Describe the new command in the getting-started guide.</p>",
        state: "Closed",
        workItemType: "Task",
        labels: ["docs"],
        assignee: null,
        author: "bo@example.test",
        createdAt: "2026-10-28T00:00:00Z",
        updatedAt: "2026-11-05T00:00:00Z",
        closedAt: "2026-11-05T00:00:00Z",
        comments: [{ id: 3, body: "The guide is updated.", author: "bo@example.test", createdAt: "2026-11-05T00:00:00Z" }],
      },
    ],
  };
}

export function linearStandInState(options: LinearStandInOptions = {}): LinearStandInState {
  const defaults = defaultLinearState();
  const state: LinearStandInState = { ...defaults, ...options.state };
  const customIssues = options.issues ?? options.state?.issues;
  if (options.issues) state.issues = options.issues;
  const teamKey = options.teamKey ?? state.teamKey;
  if (teamKey !== defaults.teamKey) {
    state.teamKey = teamKey;
    state.labels = state.labels.map((label) => (label.teamKey === defaults.teamKey ? { ...label, teamKey } : label));
    if (!customIssues) state.issues = state.issues.map((issue) => ({ ...issue, key: issue.key.replace(`${defaults.teamKey}-`, `${teamKey}-`) }));
  }
  return state;
}

export function azureStandInState(options: AzureStandInOptions = {}): AzureStandInState {
  const state: AzureStandInState = { ...defaultAzureState(), ...options.state };
  if (options.org) state.org = options.org;
  if (options.project) state.project = options.project;
  if (options.issues) state.issues = options.issues;
  return state;
}

const CLOSED_AZURE_STATES = ["closed", "done", "resolved", "removed", "completed"];

export function linearStateOf(state: LinearStandInState, name: string): LinearStateFixture {
  const found = state.states.find((row) => row.name === name);
  if (found) return found;
  const closed = ["done", "canceled", "cancelled", "duplicate", "closed", "completed", "resolved", "removed"].includes(name.toLowerCase());
  return { id: `state-${name.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`, name, type: closed ? "completed" : "started" };
}

export function memberOf(members: StandInMember[], value: string | null | undefined): StandInMember | undefined {
  if (!value) return undefined;
  const wanted = value.toLowerCase();
  return members.find((member) => member.id === value || member.login.toLowerCase() === wanted || member.name.toLowerCase() === wanted);
}

export function linearActor(state: LinearStandInState, value: string | null | undefined): Record<string, string> | null {
  const member = memberOf(state.members, value);
  if (member) return { name: member.login, displayName: member.name };
  return value ? { name: value, displayName: value } : null;
}

export function azureActor(state: AzureStandInState, value: string | null | undefined): Record<string, string> | null {
  const member = memberOf(state.members, value);
  if (member) return { uniqueName: member.login, displayName: member.name };
  return value ? { uniqueName: value, displayName: value } : null;
}

export function azureStateOf(state: AzureStandInState, name: string): AzureStateFixture {
  const trimmed = name.trim() || "Open";
  return state.states.find((row) => row.name.toLowerCase() === trimmed.toLowerCase()) ?? {
    name: trimmed,
    category: CLOSED_AZURE_STATES.includes(trimmed.toLowerCase()) ? "Completed" : "InProgress",
  };
}

export function azureStateClosed(category: string, name: string): boolean {
  const value = category.toLowerCase();
  if (["resolved", "completed", "removed"].includes(value)) return true;
  if (["proposed", "inprogress"].includes(value)) return false;
  return CLOSED_AZURE_STATES.includes(name.trim().toLowerCase());
}

function linearLabels(issue: LinearIssueFixture): { nodes: { name: string }[] } {
  return { nodes: issue.labels.map((name) => ({ name })) };
}

function linearStates(state: LinearStandInState): { nodes: LinearStateFixture[] } {
  return { nodes: state.states };
}

/** The fields every Linear issue answer carries (list and detail). */
export function linearRow(state: LinearStandInState, issue: LinearIssueFixture): Record<string, unknown> {
  const workflow = linearStateOf(state, issue.state);
  const closed = workflow.type === "completed" || workflow.type === "canceled" || workflow.type === "duplicate";
  const closedAt = closed ? issue.closedAt ?? null : null;
  return {
    identifier: issue.key,
    title: issue.title,
    url: issue.url ?? `https://linear.app/${state.teamKey.toLowerCase()}/issue/${issue.key}`,
    createdAt: issue.createdAt,
    updatedAt: issue.updatedAt,
    completedAt: workflow.type === "completed" ? closedAt : null,
    canceledAt: workflow.type === "canceled" || workflow.type === "duplicate" ? closedAt : null,
    state: { name: workflow.name, type: workflow.type },
    creator: linearActor(state, issue.author),
    assignee: linearActor(state, issue.assignee),
    labels: linearLabels(issue),
    team: { key: state.teamKey, states: linearStates(state) },
  };
}

export function linearComment(state: LinearStandInState, comment: StandInComment): Record<string, unknown> {
  return { id: comment.id, body: comment.body, createdAt: comment.createdAt, user: linearActor(state, comment.author) };
}

export function linearDetail(state: LinearStandInState, issue: LinearIssueFixture): Record<string, unknown> {
  return {
    ...linearRow(state, issue),
    description: issue.body,
    comments: { nodes: [...issue.comments].sort((a, b) => a.createdAt.localeCompare(b.createdAt)).map((row) => linearComment(state, row)) },
  };
}

export function azureComment(state: AzureStandInState, comment: AzureCommentFixture): Record<string, unknown> {
  return { id: comment.id, text: comment.body, createdDate: comment.createdAt, createdBy: azureActor(state, comment.author) };
}

/** One work item as Azure DevOps answers it (detail/list/create). */
export function azureItem(state: AzureStandInState, issue: AzureIssueFixture, origin: string): Record<string, unknown> {
  return {
    id: issue.id,
    rev: 1,
    fields: {
      "System.Id": issue.id,
      "System.WorkItemType": issue.workItemType,
      "System.Title": issue.title,
      "System.State": issue.state,
      "System.CreatedBy": azureActor(state, issue.author),
      ...(issue.assignee ? { "System.AssignedTo": azureActor(state, issue.assignee) } : {}),
      "System.CreatedDate": issue.createdAt,
      "System.ChangedDate": issue.updatedAt,
      "System.Description": issue.body,
      "System.Tags": issue.labels.join("; "),
      ...(issue.closedAt ? { "Microsoft.VSTS.Common.ClosedDate": issue.closedAt } : {}),
    },
    _links: { html: { href: `${origin}/${encodeURIComponent(state.org)}/${encodeURIComponent(state.project)}/_workitems/edit/${issue.id}` } },
  };
}

export interface Page<T> {
  nodes: T[];
  pageInfo: { hasNextPage: boolean; endCursor: string | null };
}

export function pageOf<T>(rows: T[], after: unknown, size = 100): Page<T> {
  const offset = typeof after === "string" && /^\d+$/.test(after) ? Number(after) : 0;
  const nodes = rows.slice(offset, offset + size);
  const end = offset + nodes.length;
  return { nodes, pageInfo: { hasNextPage: end < rows.length, endCursor: end < rows.length ? String(end) : null } };
}

function sameMember(members: StandInMember[], left: string | null | undefined, right: string | null | undefined): boolean {
  const a = memberOf(members, left);
  const b = memberOf(members, right);
  if (a && b) return a.id === b.id;
  return (left ?? "").toLowerCase() === (right ?? "").toLowerCase();
}

/** The Linear issues matching the variables of an OrbynIssues query. */
export function linearFilteredIssues(state: LinearStandInState, variables: Record<string, unknown>, query: string): LinearIssueFixture[] {
  if (typeof variables.team === "string" && variables.team.toUpperCase() !== state.teamKey.toUpperCase()) return [];
  const types = Array.isArray(variables.state) ? variables.state.filter((value): value is string => typeof value === "string") : null;
  const labels = Object.keys(variables)
    .filter((key) => /^label\d+$/.test(key) && typeof variables[key] === "string")
    .map((key) => variables[key] as string);
  const text = typeof variables.text === "string" ? variables.text.toLowerCase() : "";
  const me = query.includes("assignee: {isMe");
  const nobody = query.includes("assignee: {null");
  const named = !me && !nobody && typeof variables.assignee === "string" ? variables.assignee : null;
  return state.issues
    .filter((issue) => !types || types.includes(linearStateOf(state, issue.state).type))
    .filter((issue) => labels.every((label) => issue.labels.includes(label)))
    .filter((issue) => !text || issue.title.toLowerCase().includes(text) || issue.body.toLowerCase().includes(text))
    .filter((issue) => !me || sameMember(state.members, issue.assignee, state.viewerId))
    .filter((issue) => !nobody || !issue.assignee)
    .filter((issue) => !named || sameMember(state.members, issue.assignee, named))
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || a.key.localeCompare(b.key));
}

function escapeRegex(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function wiqlLiterals(query: string, field: string): string[] {
  const pattern = new RegExp(`\\[${escapeRegex(field)}\\] CONTAINS '((?:[^']|'')*)'`, "g");
  return [...query.matchAll(pattern)].map((match) => (match[1] ?? "").replaceAll("''", "'"));
}

/** The Azure DevOps work items matching a WIQL query from azure.rs. */
export function azureFilteredIssues(state: AzureStandInState, wiql: string): AzureIssueFixture[] {
  const stateClauses = [...wiql.matchAll(/\[System\.State\]\s*(<>|=)\s*'((?:[^']|'')*)'/g)].map((match) => ({
    operator: match[1],
    name: (match[2] ?? "").replaceAll("''", "'").trim().toLowerCase(),
  }));
  const excluded = stateClauses.filter((clause) => clause.operator === "<>").map((clause) => clause.name);
  const included = stateClauses.filter((clause) => clause.operator === "=").map((clause) => clause.name);
  const excludedTypes = [...wiql.matchAll(/\[System\.WorkItemType\]\s*<>\s*'((?:[^']|'')*)'/g)].map((match) =>
    (match[1] ?? "").replaceAll("''", "'").trim().toLowerCase(),
  );
  const text = wiqlLiterals(wiql, "System.Title")[0]?.toLowerCase();
  const labels = wiqlLiterals(wiql, "System.Tags").map((label) => label.toLowerCase());
  const me = wiql.includes("[System.AssignedTo] = @Me");
  const login = /\[System\.AssignedTo\] = '((?:[^']|'')*)'/.exec(wiql)?.[1]?.replaceAll("''", "'");
  const viewer = memberOf(state.members, state.viewerId);
  return state.issues
    .filter((issue) => {
      const name = issue.state.trim().toLowerCase();
      if (excludedTypes.includes(issue.workItemType.trim().toLowerCase())) return false;
      if (excluded.includes(name)) return false;
      if (included.length > 0 && !included.includes(name)) return false;
      if (text && !issue.title.toLowerCase().includes(text)) return false;
      const tags = issue.labels.map((tag) => tag.toLowerCase());
      if (!labels.every((label) => tags.some((tag) => tag.includes(label)))) return false;
      if (me && !sameMember(state.members, issue.assignee, viewer?.id ?? state.viewerId)) return false;
      if (login && !sameMember(state.members, issue.assignee, login)) return false;
      return true;
    })
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || b.id - a.id);
}

export function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

export function stringValue(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

export function stringArray(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [];
}

function linearIssue(state: LinearStandInState, wanted: string | undefined): LinearIssueFixture | undefined {
  return wanted ? state.issues.find((issue) => issue.id === wanted || issue.key === wanted) : undefined;
}

function linearCommentTarget(state: LinearStandInState, wanted: string): { issue: LinearIssueFixture; comment: StandInComment } | undefined {
  for (const issue of state.issues) {
    const comment = issue.comments.find((row) => row.id === wanted);
    if (comment) return { issue, comment };
  }
  return undefined;
}

function reactionRows(rows: StandInReaction[] | undefined): Record<string, unknown>[] {
  return (rows ?? []).map((row) => ({ id: row.id, emoji: row.emoji, user: { id: row.userId } }));
}

function reactionOwner(state: LinearStandInState, issueId: string | undefined, commentId: string | undefined): StandInReaction[] | undefined {
  if (issueId) {
    const issue = linearIssue(state, issueId);
    if (!issue) return undefined;
    issue.reactions ??= [];
    return issue.reactions;
  }
  if (!commentId) return undefined;
  const target = linearCommentTarget(state, commentId);
  if (!target) return undefined;
  target.comment.reactions ??= [];
  return target.comment.reactions;
}

function updateLinearIssue(state: LinearStandInState, issue: LinearIssueFixture, input: Record<string, unknown>): void {
  if (typeof input.title === "string") issue.title = input.title;
  if (typeof input.description === "string") issue.body = input.description;
  if (Array.isArray(input.labelIds)) {
    issue.labels = stringArray(input.labelIds).map((id) => state.labels.find((label) => label.id === id)?.name).filter((name): name is string => typeof name === "string");
  }
  if ("assigneeId" in input) issue.assignee = typeof input.assigneeId === "string" ? input.assigneeId : null;
  if (typeof input.stateId === "string") {
    const workflow = state.states.find((row) => row.id === input.stateId);
    if (workflow) {
      issue.state = workflow.name;
      const closed = ["completed", "canceled", "duplicate"].includes(workflow.type);
      issue.closedAt = closed ? new Date().toISOString() : null;
    }
  }
  issue.updatedAt = new Date().toISOString();
}

/** Answers one Linear GraphQL operation against the fixture, including the writes the client sends. */
export async function linearAnswer(
  operation: string | undefined,
  query: string,
  variables: Record<string, unknown>,
  state: LinearStandInState,
): Promise<Record<string, unknown> | "unknown" | "unsupported"> {
  switch (operation) {
    case "OrbynIssues": {
      const size = Math.max(1, Math.min(100, Number(variables.first) || 50));
      const rows = linearFilteredIssues(state, variables, query).map((issue) => linearRow(state, issue));
      return { issues: pageOf(rows, variables.after, size) };
    }
    case "OrbynIssue": {
      const issue = linearIssue(state, stringValue(variables.id));
      return { issue: issue ? linearDetail(state, issue) : null };
    }
    case "OrbynTeams":
      return { teams: { nodes: (state.teamKeys ?? [state.teamKey]).map((key) => ({ key })) } };
    case "OrbynTeamId": {
      const key = stringValue(variables.key) ?? "";
      const found = key.toUpperCase() === state.teamKey.toUpperCase();
      return { teams: { nodes: found ? [{ id: state.teamId, key: state.teamKey }] : [] } };
    }
    case "OrbynLabels":
      return {
        issueLabels: {
          nodes: state.labels.map((label) => ({ id: label.id, name: label.name, team: label.teamKey ? { key: label.teamKey } : null })),
        },
      };
    case "OrbynTeamTemplates":
      return {
        teams: {
          nodes: [{
            templates: {
              nodes: (state.templates ?? []).map((template) => ({
                id: template.id,
                name: template.name,
                description: template.description ?? "",
                content: template.content ?? "",
                type: template.type ?? "issue",
                hasFormFields: template.hasFormFields ?? false,
                templateData: template.templateData ?? {},
              })),
            },
          }],
        },
      };
    case "OrbynIssueRef": {
      const issue = linearIssue(state, stringValue(variables.id));
      return { issue: issue ? { id: issue.id, identifier: issue.key, team: { key: state.teamKey } } : null };
    }
    case "OrbynCommentRef": {
      const target = linearCommentTarget(state, stringValue(variables.id) ?? "");
      return { comment: target ? { id: target.comment.id, issue: { id: target.issue.id } } : null };
    }
    case "OrbynViewer":
      return { viewer: { id: state.viewerId } };
    case "OrbynIssueReactions": {
      const issue = linearIssue(state, stringValue(variables.id));
      return { issue: issue ? { reactions: reactionRows(issue.reactions) } : null };
    }
    case "OrbynCommentReactions": {
      const target = linearCommentTarget(state, stringValue(variables.id) ?? "");
      return { comment: target ? { issue: { id: target.issue.id }, reactions: reactionRows(target.comment.reactions) } : null };
    }
    case "OrbynIssueStored": {
      const issue = linearIssue(state, stringValue(variables.id));
      return { issue: issue ? { description: issue.body, labels: { pageInfo: { hasNextPage: issue.moreLabels === true } } } : null };
    }
    case "OrbynTeamStates":
      return { teams: { nodes: [{ states: { nodes: state.states } }] } };
    case "OrbynTeamLabels":
      return {
        teams: {
          nodes: [{
            labels: pageOf(state.labels.map((label) => ({ id: label.id, name: label.name, color: label.color ?? null })), variables.after),
          }],
        },
      };
    case "OrbynTeamMembers":
      return {
        teams: {
          nodes: [{
            members: pageOf(state.members.map((member) => ({ id: member.id, name: member.login, displayName: member.name })), variables.after),
          }],
        },
      };
    case "OrbynIssueCreate": {
      const input = record(variables.input);
      if (stringValue(input.teamId) !== state.teamId) return { issueCreate: { success: false } };
      const next = state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
      const open = state.states.find((row) => !["completed", "canceled", "duplicate"].includes(row.type)) ?? state.states[0];
      const now = new Date().toISOString();
      const issue: LinearIssueFixture = {
        id: randomUUID(),
        key: `${state.teamKey}-${next}`,
        title: stringValue(input.title) ?? "",
        body: stringValue(input.description) ?? "",
        state: open?.name ?? "Todo",
        labels: stringArray(input.labelIds).map((id) => state.labels.find((label) => label.id === id)?.name).filter((name): name is string => typeof name === "string"),
        assignee: stringValue(input.assigneeId) ?? null,
        author: state.viewerId,
        createdAt: now,
        updatedAt: now,
        comments: [],
        reactions: [],
      };
      state.issues.push(issue);
      return { issueCreate: { success: true, issue: linearDetail(state, issue) } };
    }
    case "OrbynCommentCreate": {
      const input = record(variables.input);
      const issue = linearIssue(state, stringValue(input.issueId));
      if (!issue) return { commentCreate: { success: false } };
      const now = new Date().toISOString();
      const comment: StandInComment = { id: `c-${randomUUID()}`, body: stringValue(input.body) ?? "", author: state.viewerId, createdAt: now };
      issue.comments.push(comment);
      issue.updatedAt = now;
      return { commentCreate: { success: true, comment: linearComment(state, comment) } };
    }
    case "OrbynReactionCreate": {
      const input = record(variables.input);
      const rows = reactionOwner(state, stringValue(input.issueId), stringValue(input.commentId));
      const emoji = stringValue(input.emoji) ?? "";
      if (rows && !rows.some((row) => row.emoji === emoji && row.userId === state.viewerId)) {
        rows.push({ id: `r-${randomUUID()}`, emoji, userId: state.viewerId });
      }
      return { reactionCreate: { success: true } };
    }
    case "OrbynReactionDelete": {
      const wanted = stringValue(variables.id);
      for (const issue of state.issues) {
        issue.reactions = (issue.reactions ?? []).filter((row) => row.id !== wanted);
        for (const comment of issue.comments) comment.reactions = (comment.reactions ?? []).filter((row) => row.id !== wanted);
      }
      return { reactionDelete: { success: true } };
    }
    case "OrbynIssueUpdate": {
      const issue = linearIssue(state, stringValue(variables.id));
      if (!issue) return { issueUpdate: { success: false } };
      updateLinearIssue(state, issue, record(variables.input));
      return { issueUpdate: { success: true } };
    }
    default:
      return query.trimStart().startsWith("mutation") ? "unsupported" : "unknown";
  }
}
