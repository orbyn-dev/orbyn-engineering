import { request } from "../../../../api/client";
import type { DirectBotMessageEditRequest } from "../../../../generated/DirectBotMessageEditRequest";
import type { DirectBotMessageRequest } from "../../../../generated/DirectBotMessageRequest";
import type { DirectBotMessageResponse } from "../../../../generated/DirectBotMessageResponse";
import type { DirectBotMessagesResponse } from "../../../../generated/DirectBotMessagesResponse";
import type { PresentDeliverableRequest } from "../../../../generated/PresentDeliverableRequest";
import type { RemoveDeliverableRequest } from "../../../../generated/RemoveDeliverableRequest";
import type { SessionDeliverable } from "../../../../generated/SessionDeliverable";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import type { CrewJobLog } from "./jobLog";
import { jobLogPath } from "./jobLog";

const q = encodeURIComponent;

/** Reads the thread-scoped session view (GET /api/crew/threads/{id}/session). Never starts a run. */
export function getThreadSession(threadId: string, signal?: AbortSignal): Promise<ThreadSessionView> {
  return request<ThreadSessionView>(
    "GET",
    `/api/crew/threads/${q(threadId)}/session`,
    undefined,
    signal,
    { share: true, fresh: true },
  );
}

/**
 * Reads one job's redacted log: no cursor returns the bounded tail window, a cursor returns the
 * delta since it. Local read; the job is scoped to the selected thread, never a client path.
 */
export function getCrewJobLog(
  threadId: string,
  jobId: string,
  cursor: number | null,
  signal?: AbortSignal,
): Promise<CrewJobLog> {
  return request<CrewJobLog>("GET", jobLogPath(threadId, jobId, cursor), undefined, signal, { fresh: true });
}

/** Reads durable human-to-bot message records, oldest of the newest page first. */
export function getDirectBotMessages(
  threadId: string,
  botId: string,
  signal?: AbortSignal,
): Promise<DirectBotMessagesResponse> {
  return request<DirectBotMessagesResponse>(
    "GET",
    `/api/crew/threads/${q(threadId)}/bots/${q(botId)}/messages`,
    undefined,
    signal,
    { share: true, fresh: true },
  );
}

/** Sends one direct message under its durable client id; retries reuse the same id. */
export function postDirectBotMessage(
  threadId: string,
  botId: string,
  body: DirectBotMessageRequest,
  signal?: AbortSignal,
): Promise<DirectBotMessageResponse> {
  return request<DirectBotMessageResponse>(
    "POST",
    `/api/crew/threads/${q(threadId)}/bots/${q(botId)}/messages`,
    body,
    signal,
  );
}

/** Edits one queued direct message's prompt while its queue item is still waiting. Person route. */
export function editDirectBotMessage(
  threadId: string,
  botId: string,
  messageId: string,
  body: DirectBotMessageEditRequest,
  signal?: AbortSignal,
): Promise<DirectBotMessageResponse> {
  return request<DirectBotMessageResponse>(
    "PATCH",
    `/api/crew/threads/${q(threadId)}/bots/${q(botId)}/messages/${q(messageId)}`,
    body,
    signal,
  );
}

/** Removes one queued direct message before it starts; idempotent by message id. Person route. */
export function removeDirectBotMessage(
  threadId: string,
  botId: string,
  messageId: string,
  signal?: AbortSignal,
): Promise<DirectBotMessageResponse> {
  return request<DirectBotMessageResponse>(
    "DELETE",
    `/api/crew/threads/${q(threadId)}/bots/${q(botId)}/messages/${q(messageId)}`,
    undefined,
    signal,
  );
}

/** Stops one stoppable background job on the thread that reported it. */
export function stopBackgroundJob(threadId: string, taskId: string, signal?: AbortSignal): Promise<void> {
  return request<void>(
    "POST",
    `/api/threads/${q(threadId)}/background-tasks/${q(taskId)}/stop`,
    undefined,
    signal,
  );
}

/**
 * Presents one selected final file for a Crew task. Person/local-only route: the transport sends
 * the person key (x-orbyn-person) for this exact path; an unsafe, out-of-scope, absent or
 * unfinished file is refused by the service with a readable message.
 */
export function presentDeliverable(
  threadId: string,
  body: PresentDeliverableRequest,
  signal?: AbortSignal,
): Promise<SessionDeliverable> {
  return request<SessionDeliverable>(
    "POST",
    `/api/crew/threads/${q(threadId)}/session/deliverables`,
    body,
    signal,
  );
}

/** Removes one presented path from this conversation's session view; idempotent by path. Person-route only. */
export function removeDeliverable(
  threadId: string,
  body: RemoveDeliverableRequest,
  signal?: AbortSignal,
): Promise<void> {
  return request<void>(
    "POST",
    `/api/crew/threads/${q(threadId)}/session/deliverables/remove`,
    body,
    signal,
  );
}
