import { ApiFailure } from "../../../api/client";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import { useConnection } from "../../../product/state/connection";
import { getThreadBots, getThreadBotSummary, type ThreadChannelEvent } from "../home/crewChannelApi";
import { flowApi } from "../flow/live/api";

/**
 * Preview-gated safe reader for Flow crews. Never requests `/api/crew/flow/crews`
 * when `crewPreview` is off, and catches 404 or network errors cleanly to return `[]`.
 */
export async function readCrewFlowCrewsSafe(signal?: AbortSignal): Promise<FlowCrewRow[]> {
  if (!useConnection.getState().crewPreview) return [];
  try {
    return await flowApi.crews(signal);
  } catch {
    return [];
  }
}

export async function readCrewThreadBotSummarySafe(ids: readonly string[], signal?: AbortSignal): Promise<ThreadChannelEvent[]> {
  if (!useConnection.getState().crewPreview || !ids.length || signal?.aborted) return [];
  try {
    return await getThreadBotSummary(ids, signal);
  } catch {
    return [];
  }
}

export type ThreadBotsReadResult =
  | { status: "ok"; data: ThreadBotsResponse }
  | { status: "not_found" }
  | { status: "unavailable" };

/**
 * Preview-gated safe reader for a thread's delegated Crew bots. Never requests
 * `/api/crew/threads/{id}/bots` when `crewPreview` is off.
 */
export async function readCrewThreadBotsSafe(
  threadId: string,
  signal?: AbortSignal,
): Promise<ThreadBotsReadResult> {
  if (!useConnection.getState().crewPreview) return { status: "unavailable" };
  try {
    const data = await getThreadBots(threadId, signal, false);
    return { status: "ok", data };
  } catch (error) {
    if (error instanceof ApiFailure && error.status === 404) {
      return { status: "not_found" };
    }
    return { status: "unavailable" };
  }
}
