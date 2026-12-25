// The reads the inbox adds to the Autopilot client: the after-merge Review queue and the background crews with their runs.
// Held commands and stops come from `approvals/api.ts`. One write lives here: dismissing a shared needs-you item on this device.
// Every answer goes through the guards that already exist. Every Crew route answers 404 while Crew Preview is off.
import { ApiFailure, request } from "../../../api/client";
import type { AutopilotAnswerBody } from "../../../generated/AutopilotAnswerBody";
import type { AutopilotAnswered } from "../../../generated/AutopilotAnswered";
import type { AutopilotCommentPreview } from "../../../generated/AutopilotCommentPreview";
import type { AutopilotDigest } from "../../../generated/AutopilotDigest";
import type { AutopilotRevertCheck } from "../../../generated/AutopilotRevertCheck";
import type { AutopilotMergeQueue } from "../../../generated/AutopilotMergeQueue";
import type { AutopilotReviewItem } from "../../../generated/AutopilotReviewItem";
import type { AutopilotWatch } from "../../../generated/AutopilotWatch";
import type { AutopilotReviewQueue } from "../../../generated/AutopilotReviewQueue";
import type { BackgroundCrew } from "../../../generated/BackgroundCrew";
import type { BackgroundCrewList } from "../../../generated/BackgroundCrewList";
import type { BackgroundRun } from "../../../generated/BackgroundRun";
import type { BackgroundRunList } from "../../../generated/BackgroundRunList";
import type { FlowBoard } from "../../../generated/FlowBoard";
import type { FlowCard } from "../../../generated/FlowCard";
import type { FlowCrewList } from "../../../generated/FlowCrewList";
import type { NeedsYouAnswerBody } from "../../../generated/NeedsYouAnswerBody";
import type { NeedsYouAnswered } from "../../../generated/NeedsYouAnswered";
import type { NeedsYouDismissBody } from "../../../generated/NeedsYouDismissBody";
import type { NeedsYouDismissed } from "../../../generated/NeedsYouDismissed";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import type { NeedsYouKind } from "../../../generated/NeedsYouKind";
import { fetchNeedsYouList, invalidateNeedsYouSnapshot } from "./poll/coordinator";

const PAGE = 200;
/** The most pages one read follows, so a very long queue cannot hold the inbox open. */
const PAGES = 5;

const get = <T,>(path: string, signal?: AbortSignal) => request<T>("GET", path, undefined, signal);

/** Reads a paged route until it ends or `PAGES` pages are read. */
async function pages<T extends { next_offset?: number | null }, Item>(path: (offset: number) => string, items: (page: T) => Item[], signal?: AbortSignal): Promise<Item[]> {
  const all: Item[] = [];
  let next: number | null = 0;
  for (let count = 0; next !== null && count < PAGES; count += 1) {
    const page: T = await get<T>(path(next), signal);
    all.push(...items(page));
    next = page.next_offset ?? null;
  }
  return all;
}

export interface SharedWaiting {
  watch: { items: NeedsYouItem[]; names: Record<string, string> };
  stopped: { items: NeedsYouItem[] };
  twice: { items: NeedsYouItem[] };
  /** A task a trip wire or its budget stopped (`tripwire_stop`). */
  stops: { items: NeedsYouItem[] };
  /** A merge the queue holds for the person's release (`merge_gate_waiting`). */
  gate: { items: NeedsYouItem[] };
  /** A merge that landed and waits for the person's review (`merge_waiting`). */
  review: { items: NeedsYouItem[] };
  /** A task whose worker asked the person a question (`task_needs_person`). */
  questions: { items: NeedsYouItem[] };
  /** A task held on a check only a person can make (`manual_check`). */
  manual: { items: NeedsYouItem[] };
  /** Tasks or live low-disk pauses refused at start (`could_not_start`). */
  couldNotStart: { items: NeedsYouItem[] };
  /** Open bounded repair proposals for watched features (`repair_proposal`). */
  repairs: { items: NeedsYouItem[] };
  /** Summary-only fallback buckets carried inside `/api/crew/needs-you` when held/background detail calls are deferred. */
  commandApproval?: { items: NeedsYouItem[] };
  backgroundReview?: { items: NeedsYouItem[] };
}

async function watchNames(items: NeedsYouItem[], signal?: AbortSignal): Promise<Record<string, string>> {
  if (items.length === 0) return {};
  const crews = await pages<BackgroundCrewList, BackgroundCrew>((offset) => `/api/crew/background?limit=${PAGE}&offset=${offset}`, (page) => page.crews, signal);
  return Object.fromEntries(crews.map((crew) => [crew.id, crew.name]));
}

// The device-wide list already reports every waiting kind, up to its 200-item cap.
// Join the in-flight Inbox read only. A capped, missing or failed index cannot
// rule out a decision, so keep the independent detail reads in those cases.
async function needsDetails(kind: "could_not_start" | "background_review", signal?: AbortSignal): Promise<boolean> {
  try {
    const { items, count } = await fetchNeedsYouList(signal, { maxAgeMs: 0 });
    return count !== items.length || count >= 200 || items.some((item) => item.kind === kind);
  } catch (error) {
    if (signal?.aborted) throw error;
    return true;
  }
}

export const needsApi = {
  /** The tasks refused at their start: the Needs you column of every crew's board, the cards that say so. */
  async couldNotStart(signal?: AbortSignal): Promise<FlowCard[]> {
    if (!await needsDetails("could_not_start", signal)) return [];
    const crews = await pages<FlowCrewList, string>((offset) => `/api/crew/flow/crews?limit=${PAGE}&offset=${offset}`, (page) => page.crews.map((crew) => crew.id), signal);
    const boards = await Promise.all(crews.map((crew) => get<FlowBoard>(`/api/crew/flow/board?crew=${encodeURIComponent(crew)}&column=needs_you&limit=50&offset=0`, signal)));
    return boards.flatMap((board) => board.columns.flatMap((column) => column.cards)).filter((card) => card.could_not_start);
  },
  /** The first page of the after-merge Review queue, as the service sent it: the merges, the total and what waits elsewhere. */
  reviewPage: (signal?: AbortSignal): Promise<AutopilotReviewQueue> => get<AutopilotReviewQueue>(`/api/crew/autopilot/review?limit=${PAGE}&offset=0`, signal),
  /**
   * The merge queue in the order the service sends it: each candidate's state, position, size and risk tier, the queue's counts and
   * the dry-run forecast of what would conflict now. One page, as the queue read is paged.
   */
  mergeQueue: (signal?: AbortSignal): Promise<AutopilotMergeQueue> => get<AutopilotMergeQueue>(`/api/crew/autopilot/merge-queue?limit=${PAGE}&offset=0`, signal),
  /**
   * What merged, what waits for review and what was reverted in the last `hours` (1 to 720; the service's own window). The daily
   * digest asks for 24. It carries the counts and the merges, and the queue's read carries the rows of the waiting group.
   */
  digest: (hours: number, signal?: AbortSignal): Promise<AutopilotDigest> => get<AutopilotDigest>(`/api/crew/autopilot/digest?hours=${hours}`, signal),
  /** What the watch on main found: the merges with their watch state, the latest breaks and reverts, and a bisect in progress. */
  watch: (signal?: AbortSignal): Promise<AutopilotWatch> => get<AutopilotWatch>(`/api/crew/autopilot/watch?limit=${PAGE}&offset=0`, signal),
  /**
   * The merges after one on its branch, read before the person asks to revert it. A read: the revert's own check decides.
   * The task id comes from the queue's own read; it is encoded for the path.
   */
  revertCheck: (task: string, signal?: AbortSignal): Promise<AutopilotRevertCheck> => get<AutopilotRevertCheck>(`/api/crew/autopilot/review/${encodeURIComponent(task)}/revert-check`, signal),
  /**
   * A person's answer to one merge of the Review queue. `merge_commit` is the commit the person saw, so a merge that changed since
   * is refused; `text` is the comment (1 to 2000 characters) for the comment answer only. Person-class: the shell's key rides on it.
   */
  answerReview: (answer: "looks-good" | "comment" | "revert", task: string, body: AutopilotAnswerBody): Promise<AutopilotAnswered> =>
    request<AutopilotAnswered>("POST", `/api/crew/autopilot/review/${encodeURIComponent(task)}/${answer}`, body),
  /**
   * The brief a comment would give the crew's fix task, written by the service with the function the comment answer uses. A read in
   * a POST: nothing is stored, started or logged. A merge that changed since, a reverted one or a text out of bounds is refused.
   */
  commentPreview: (task: string, body: { merge_commit: string; text: string }, signal?: AbortSignal): Promise<AutopilotCommentPreview> =>
    request<AutopilotCommentPreview>("POST", `/api/crew/autopilot/review/${encodeURIComponent(task)}/comment-preview`, body, signal),
  /** The after-merge Review queue. */
  reviewQueue: (signal?: AbortSignal): Promise<AutopilotReviewItem[]> =>
    pages<AutopilotReviewQueue, AutopilotReviewItem>((offset) => `/api/crew/autopilot/review?limit=${PAGE}&offset=${offset}`, (page) => page.items, signal),
  /**
   * The shared Needs you read, once, for the kinds this inbox assembles from it: the watch rows (KC6: a watch that turned failing,
   * and one whose checks in a row could not run), the tasks whose worker could not be stopped (KC2) a task whose worker stopped
   * twice after its one resume (KC8), a merge the queue holds for the person's release, a merge that landed and waits for the
   * person's review and the questions tasks ask the person. Every
   * other item is assembled by its own source in `useNeedsYou`. A watch row names its crate
   * through the background crew list, read for the name only. A stopped task's item carries its own name, engine and model, so no
   * board is read for it. A service without the read answers 404 and an older one never sends a kind: either way the rows are not
   * drawn, which is not an error.
   */
  async sharedWaiting(signal?: AbortSignal, options?: { watchNames?: boolean }): Promise<SharedWaiting> {
    let all: NeedsYouItem[];
    try {
      all = (await fetchNeedsYouList(signal, { maxAgeMs: 0 })).items;
    } catch (failure) {
      if (failure instanceof ApiFailure && failure.status === 404) return { watch: { items: [], names: {} }, stopped: { items: [] }, twice: { items: [] }, stops: { items: [] }, gate: { items: [] }, review: { items: [] }, questions: { items: [] }, manual: { items: [] }, couldNotStart: { items: [] }, repairs: { items: [] } };
      throw failure;
    }
    const watchItems = all.filter((one) => one.kind === "watch_failing" || one.kind === "watch_could_not_run");
    const stoppedItems = all.filter((one) => one.kind === "could_not_stop");
    const twiceItems = all.filter((one) => one.kind === "worker_stopped_twice");
    const tripwireStops = all.filter((one) => one.kind === "tripwire_stop");
    const gateItems = all.filter((one) => one.kind === "merge_gate_waiting");
    const reviewItems = all.filter((one) => one.kind === "merge_waiting");
    const manualRows = all.filter((one) => one.kind === "manual_check");
    const questionRows = all.filter((one) => one.kind === "task_needs_person");
    const couldNotStartRows = all.filter((one) => one.kind === "could_not_start");
    const repairRows = all.filter((one) => one.kind === "repair_proposal");
    const commandApproval = all.filter((one) => one.kind === "command_approval");
    const backgroundReview = all.filter((one) => one.kind === "background_review");
    // A watch's name is enrichment: when the crew list cannot be read the row keeps its id (as `watchItems` does for an unknown crew),
    // and the stopped-task rows still draw. An abort still stops the read.
    const names = options?.watchNames === false
      ? {}
      : await watchNames(watchItems, signal).catch((failure: unknown) => {
          if (signal?.aborted) throw failure;
          return {} as Record<string, string>;
        });
    return { watch: { items: watchItems, names }, stopped: { items: stoppedItems }, twice: { items: twiceItems }, stops: { items: tripwireStops }, gate: { items: gateItems }, review: { items: reviewItems }, questions: { items: questionRows }, manual: { items: manualRows }, couldNotStart: { items: couldNotStartRows }, repairs: { items: repairRows }, commandApproval: { items: commandApproval }, backgroundReview: { items: backgroundReview } };
  },
  /**
   * Hides one dismissible shared item on this device. The audit row and the dismissal are the service's; the task, run or
   * merge behind the item is never touched. A service without the route (or with Preview off) answers 404, which the Inbox
   * reads as "keep hiding it here".
   */
  dismissNeedsYou(
    kind: NeedsYouKind,
    id: string,
    expected?: { expected_since?: string; expected_version?: string },
  ): Promise<NeedsYouDismissed> {
    invalidateNeedsYouSnapshot();
    const body: NeedsYouDismissBody = {
      kind,
      id,
      ...(expected?.expected_since ? { expected_since: expected.expected_since } : {}),
      ...(expected?.expected_version ? { expected_version: expected.expected_version } : {}),
    };
    return request<NeedsYouDismissed>("POST", "/api/crew/needs-you/dismiss", body).then((result) => {
      invalidateNeedsYouSnapshot();
      return result;
    });
  },
  /** Submits a person's direct reply to an open worker `crew_ask` question from the Needs you inbox. */
  answerNeedsYou(questionId: string, answer: string): Promise<NeedsYouAnswered> {
    invalidateNeedsYouSnapshot();
    const body: NeedsYouAnswerBody = { question_id: questionId, answer };
    return request<NeedsYouAnswered>("POST", "/api/crew/needs-you/answer", body).then((result) => {
      invalidateNeedsYouSnapshot();
      return result;
    });
  },
  /** The background crews that have a run waiting for review, each with its runs. */
  async backgroundWaiting(signal?: AbortSignal): Promise<{ crew: BackgroundCrew; runs: BackgroundRun[] }[]> {
    if (!await needsDetails("background_review", signal)) return [];
    const crews = await pages<BackgroundCrewList, BackgroundCrew>((offset) => `/api/crew/background?limit=${PAGE}&offset=${offset}`, (page) => page.crews, signal);
    return Promise.all(
      crews
        .filter((crew) => crew.reviews_waiting > 0)
        .map(async (crew) => ({
          crew,
          runs: await pages<BackgroundRunList, BackgroundRun>((offset) => `/api/crew/background/${encodeURIComponent(crew.id)}/runs?limit=${PAGE}&offset=${offset}`, (page) => page.runs, signal),
        })),
    );
  },
};
