import { request } from "../../../../api/client";
import type { DirectBotMessageRequest } from "../../../../generated/DirectBotMessageRequest";
import type { DirectBotMessageResponse } from "../../../../generated/DirectBotMessageResponse";
import type { DirectBotMessagesResponse } from "../../../../generated/DirectBotMessagesResponse";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";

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

/** Stops one stoppable background job on the thread that reported it. */
export function stopBackgroundJob(threadId: string, taskId: string, signal?: AbortSignal): Promise<void> {
  return request<void>(
    "POST",
    `/api/threads/${q(threadId)}/background-tasks/${q(taskId)}/stop`,
    undefined,
    signal,
  );
}
