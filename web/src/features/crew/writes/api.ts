// The Crew writes the beta has: cancel a task, run its checks again, run them on its pull request's current head, and start a task from a person's brief. Each is the
// person's own click (never a load, a focus or a retry of a read). Cancel and re-run have no body unless the person typed a
// reason; a start names the project and the person's text. No answer carries a command, output or check text.
import { ApiFailure, request } from "../../../api/client";
import type { CrewHeadProofDone } from "../../../generated/CrewHeadProofDone";
import type { CrewReassignBody } from "../../../generated/CrewReassignBody";
import type { CrewTaskCancel } from "../../../generated/CrewTaskCancel";
import type { CrewTaskFromBrief } from "../../../generated/CrewTaskFromBrief";
import type { CrewTaskFromBriefDone } from "../../../generated/CrewTaskFromBriefDone";
import type { CrewTaskCancelled } from "../../../generated/CrewTaskCancelled";
import type { CrewTaskRetried } from "../../../generated/CrewTaskRetried";
import type { CrewTaskRerun } from "../../../generated/CrewTaskRerun";
import type { CrewTaskRerunDone } from "../../../generated/CrewTaskRerunDone";

/** The route's own limit on a reason: 1 to 200 characters. */
export const REASON_MAX = 200;

/** The body of a write: nothing when the person gave no reason, else `{ reason }`. */
export function bodyOf(reason: string): CrewTaskCancel | CrewTaskRerun | undefined {
  const text = reason.trim().slice(0, REASON_MAX);
  return text === "" ? undefined : { reason: text };
}

/**
 * A task id as the service takes it (its `valid_id`): 1 to 96 of letters, digits and : _ - . , and never a leading dot. Anything
 * else is refused here, before a request: `encodeURIComponent` leaves dots alone, so `..` would be resolved by the browser into a
 * different route.
 */
export const validTaskId = (id: string): boolean => id.length <= 96 && /^[A-Za-z0-9:_-][A-Za-z0-9:_.-]*$/.test(id);

function path(id: string, what: "cancel" | "rerun-checks" | "prove-head" | "retry-elsewhere" | "reassign"): string {
  if (!validTaskId(id)) throw new ApiFailure("invalid", "That task’s id is not valid.", 0);
  return `/api/crew/tasks/${encodeURIComponent(id)}/${what}`;
}

export const writesApi = {
  cancel: (id: string, reason: string): Promise<CrewTaskCancelled> => request<CrewTaskCancelled>("POST", path(id, "cancel"), bodyOf(reason)),
  /** A task that could not start: cancelled, and its lead asked to start it again. No body. */
  retry: (id: string): Promise<CrewTaskRetried> => request<CrewTaskRetried>("POST", path(id, "retry-elsewhere")),
  /** A task that could not start, started again on the engine the person chose (the board's chip id). Answers as retry does. */
  reassign: (id: string, engine: string): Promise<CrewTaskRetried> =>
    request<CrewTaskRetried>("POST", path(id, "reassign"), { engine } satisfies CrewReassignBody),
  /** Can take up to 30 minutes: nothing times it out, retries it or polls it. */
  rerun: (id: string, reason: string): Promise<CrewTaskRerunDone> => request<CrewTaskRerunDone>("POST", path(id, "rerun-checks"), bodyOf(reason)),
  /** The checks on the pull request's current head, stored as that head's proof. No body. Can take up to 30 minutes: nothing times it out, retries it or polls it. */
  prove: (id: string): Promise<CrewHeadProofDone> => request<CrewHeadProofDone>("POST", path(id, "prove-head")),
};

/** Starts one Crew task from the person's goal and brief. Evidence is ids only; the service reads and redacts the block. */
export const startCrewFromBrief = (body: CrewTaskFromBrief): Promise<CrewTaskFromBriefDone> =>
  request<CrewTaskFromBriefDone>("POST", "/api/crew/tasks", body);
