// The reads Flow has: the crews that have work, a crew's tasks with the ten cells of each, one task zoomed, the task reads
// of its Run page and of its checks, artifacts and diff, and one reviewer lane in full. Review consent is an explicit
// local-person write; every Crew route is hidden with Preview off.
import { ApiFailure, request } from "../../../../api/client";
import type { AddTaskCheckBody } from "../../../../generated/AddTaskCheckBody";
import type { FlowCrewList } from "../../../../generated/FlowCrewList";
import type { FlowCrewRow } from "../../../../generated/FlowCrewRow";
import type { FlowFilter } from "../../../../generated/FlowFilter";
import type { FlowFindingDismissal } from "../../../../generated/FlowFindingDismissal";
import type { FlowRunAddedCheck } from "../../../../generated/FlowRunAddedCheck";
import type { FlowRunLink } from "../../../../generated/FlowRunLink";
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import type { FlowRunVerifyResult } from "../../../../generated/FlowRunVerifyResult";
import type { CrewTaskLedger } from "../../../../generated/CrewTaskLedger";
import type { CrewTaskLedgerLine } from "../../../../generated/CrewTaskLedgerLine";
import type { FlowLaneDetail } from "../../../../generated/FlowLaneDetail";
import type { FlowTaskArtifacts } from "../../../../generated/FlowTaskArtifacts";
import type { FlowTaskArtifactDiff } from "../../../../generated/FlowTaskArtifactDiff";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import type { FlowTaskList } from "../../../../generated/FlowTaskList";
import type { CrewReviewConsentInput } from "../../../../generated/CrewReviewConsentInput";
import type { CrewReviewConsentAnswer } from "../../../../generated/CrewReviewConsentAnswer";
import { validTaskId } from "../../writes/api";

/** The route's own cap on one page. */
export const CREW_PAGE = 200;
export const TASK_PAGE = 50;
/** The most crew pages one read follows. */
const CREW_PAGES = 5;

const get = <T,>(path: string, signal?: AbortSignal) => request<T>("GET", path, undefined, signal);

export interface TaskQuery {
  crew: string;
  filter: FlowFilter;
  q: string;
  engine: string | null;
  offset: number;
}

/** The query string of a task read. A filter of `all`, an empty search and no engine are left out. */
export function tasksPath(query: TaskQuery): string {
  const params = new URLSearchParams({ crew: query.crew, limit: String(TASK_PAGE) });
  if (query.filter !== "all") params.set("filter", query.filter);
  if (query.q.trim() !== "") params.set("q", query.q.trim());
  if (query.engine) params.set("engine", query.engine);
  if (query.offset > 0) params.set("offset", String(query.offset));
  return `/api/crew/flow/tasks?${params.toString()}`;
}

/** One work task's Run page: the prompt, the checks, what was not verified, the commit and the pull request. */
export const readRun = (id: string, signal?: AbortSignal): Promise<FlowRunPage> =>
  get<FlowRunPage>(`/api/crew/flow/tasks/${encodeURIComponent(id)}/run`, signal);

/** Verifies this run's local Ed25519 proof signature on this device (read-only check; never blocks reading). */
export const verifyRun = (id: string, signal?: AbortSignal): Promise<FlowRunVerifyResult> => {
  if (!validTaskId(id)) throw new ApiFailure("invalid", "That task’s id is not valid.", 0);
  return request<FlowRunVerifyResult>("POST", `/api/crew/flow/runs/${encodeURIComponent(id)}/verify`, undefined, signal);
};

/**
 * The Crew task whose run published one project's pull request: what the pull request page's Run tab reads. A `404` means
 * no Crew task made it (or this service has no such read), and there is no Run tab.
 */
export const readRunLink = (project: string, number: number, signal?: AbortSignal): Promise<FlowRunLink> =>
  get<FlowRunLink>(`/api/crew/flow/run-link?project=${encodeURIComponent(project)}&number=${number}`, signal);

/** One task's checks, the artifacts they named and the change they read, pinned to the commit the task started from. */
export const readTaskArtifacts = (id: string, signal?: AbortSignal): Promise<FlowTaskArtifacts> =>
  get<FlowTaskArtifacts>(`/api/crew/flow/tasks/${encodeURIComponent(id)}/artifacts`, signal);

/** One task's pinned read-only unified diff (`base..checked_commit`), with checkout head, author, branch and lease. */
export const readTaskArtifactDiff = (id: string, signal?: AbortSignal): Promise<FlowTaskArtifactDiff> =>
  get<FlowTaskArtifactDiff>(`/api/crew/flow/tasks/${encodeURIComponent(id)}/artifacts/diff`, signal);

/** One task's read-only gate provenance (`code`, `finding`, or `person`) with H1-gated reasons. */
export const readTaskGates = (id: string, signal?: AbortSignal): Promise<FlowTaskGates> =>
  get<FlowTaskGates>(`/api/crew/flow/tasks/${encodeURIComponent(id)}/gates`, signal);

/**
 * One reviewer lane in full: the row the zoom shows, what it was given, the repository rule that asked for it and its
 * findings. Both the task and the lane are encoded; the lane is the lane's own name, as the zoom shows it.
 */
export const readLane = (id: string, lane: string, signal?: AbortSignal): Promise<FlowLaneDetail> =>
  get<FlowLaneDetail>(`/api/crew/flow/tasks/${encodeURIComponent(id)}/lanes/${encodeURIComponent(lane)}`, signal);

/** The most ledger pages one task read follows. */
const LEDGER_PAGES = 5;
const LEDGER_PAGE = 100;

/** One task's restart history: the service's own fixed lines, oldest first, following `next_offset` for a few pages. */
export async function readTaskLedger(id: string, signal?: AbortSignal): Promise<CrewTaskLedgerLine[]> {
  const all: CrewTaskLedgerLine[] = [];
  let next: number | null = 0;
  for (let count = 0; next !== null && count < LEDGER_PAGES; count += 1) {
    const page: CrewTaskLedger = await get<CrewTaskLedger>(`/api/crew/tasks/${encodeURIComponent(id)}/ledger?limit=${LEDGER_PAGE}&offset=${next}`, signal);
    all.push(...page.lines);
    next = page.next_offset ?? null;
  }
  return all;
}

export interface CrewFindingDismissed {
  task: string;
  finding: string;
  lane: string;
  dismissal: FlowFindingDismissal;
}

/** Finding ids may be `sha256:<hex>` or short test ids; path separators and `..` traversal are rejected before sending. */
export const validFindingId = (id: string): boolean =>
  id.length > 0 &&
  id.length <= 128 &&
  !id.includes("..") &&
  !id.includes("/") &&
  !id.includes("\\") &&
  /^[A-Za-z0-9:_-][A-Za-z0-9:_.-]*$/.test(id);

export const flowApi = {
  consent: (task: string, input: CrewReviewConsentInput): Promise<CrewReviewConsentAnswer> => {
    if (!validTaskId(task)) throw new ApiFailure("invalid", "That task’s id is not valid.", 0);
    return request<CrewReviewConsentAnswer>("POST", `/api/crew/review/${encodeURIComponent(task)}/consent`, input);
  },
  dismissFinding: (findingId: string, reason?: string): Promise<CrewFindingDismissed> => {
    if (!validFindingId(findingId)) throw new ApiFailure("invalid", "That finding’s id is not valid.", 0);
    const trimmed = reason?.trim() ?? "";
    return request<CrewFindingDismissed>(
      "POST",
      `/api/crew/flow/findings/${encodeURIComponent(findingId)}/dismiss`,
      trimmed === "" ? {} : { reason: trimmed },
    );
  },
  addTaskCheck: (task: string, body: AddTaskCheckBody): Promise<FlowRunAddedCheck> => {
    if (!validTaskId(task)) throw new ApiFailure("invalid", "That task’s id is not valid.", 0);
    return request<FlowRunAddedCheck>("POST", `/api/crew/tasks/${encodeURIComponent(task)}/checks`, body);
  },
  /** The crews that have work, newest first, following `next_offset` for a few pages. */
  async crews(signal?: AbortSignal): Promise<FlowCrewRow[]> {
    const all: FlowCrewRow[] = [];
    let next: number | null = 0;
    for (let count = 0; next !== null && count < CREW_PAGES; count += 1) {
      const page: FlowCrewList = await get<FlowCrewList>(`/api/crew/flow/crews?limit=${CREW_PAGE}&offset=${next}`, signal);
      all.push(...page.crews);
      next = page.next_offset ?? null;
    }
    return all;
  },
  tasks: (query: TaskQuery, signal?: AbortSignal): Promise<FlowTaskList> => get<FlowTaskList>(tasksPath(query), signal),
  task: (id: string, signal?: AbortSignal): Promise<FlowTaskDetail> => get<FlowTaskDetail>(`/api/crew/flow/tasks/${encodeURIComponent(id)}`, signal),
  run: readRun,
  verifyRun,
  runLink: readRunLink,
  artifacts: readTaskArtifacts,
  artifactDiff: readTaskArtifactDiff,
  gates: readTaskGates,
  lane: readLane,
  ledger: readTaskLedger,
};
