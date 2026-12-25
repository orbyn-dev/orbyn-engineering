import { authHeaders, request } from "../../../api/client";
import { serviceUrl } from "../../../api/origin";
import { followTopic } from "../../../api/streamHub";
import type { Run } from "../../../generated/Run";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGlobalSettings } from "../../../generated/CrewGlobalSettings";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../generated/ProjectCrewProfile";
import type { BotSelectionView } from "../../../generated/BotSelectionView";
import type { SelectionRecord } from "../../../generated/SelectionRecord";
import type { SetThreadChiefCommsMode } from "../../../generated/SetThreadChiefCommsMode";
import type { SetupProbeProposal } from "../../../generated/SetupProbeProposal";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import type { ThreadChannelEvent } from "../../../generated/ThreadChannelEvent";
import type { ThreadPostDecision } from "../../../generated/ThreadPostDecision";
import type { ThreadPostRequest } from "../../../generated/ThreadPostRequest";
import type { ThreadSessionView } from "../../../generated/ThreadSessionView";
import { useConnection } from "../../../product/state/connection";

export type {
  BotSelectionView,
  CrewGlobalSettings,
  SelectionRecord,
  SetupProbeProposal,
  ThreadBotsResponse,
  ThreadChannelEvent,
  ThreadPostDecision,
  ThreadPostRequest,
  WireProjectCrewProfile,
};

const q = encodeURIComponent;

/** Reads persisted global Crew defaults (`GET /api/crew/settings`). */
export function getCrewSettings(signal?: AbortSignal, fresh = true): Promise<CrewGlobalSettings> {
  return request<CrewGlobalSettings>("GET", "/api/crew/settings", undefined, signal, { share: true, fresh });
}

/** Saves global Crew defaults (`PUT /api/crew/settings`). */
export function putCrewSettings(
  body: CrewGlobalSettings,
  signal?: AbortSignal,
): Promise<CrewGlobalSettings> {
  return request<CrewGlobalSettings>("PUT", "/api/crew/settings", body, signal);
}

/** Reads a project's Crew profile (`GET /api/crew/projects/{id}/profile`). */
export function getProjectCrewProfile(
  projectId: string,
  signal?: AbortSignal,
  fresh = true,
): Promise<WireProjectCrewProfile> {
  return request<WireProjectCrewProfile>(
    "GET",
    `/api/crew/projects/${q(projectId)}/profile`,
    undefined,
    signal,
    { share: true, fresh },
  );
}

/** Saves a project's Crew profile (`PUT /api/crew/projects/{id}/profile`). */
export function putProjectCrewProfile(
  projectId: string,
  body: WireProjectCrewProfile,
  signal?: AbortSignal,
): Promise<WireProjectCrewProfile> {
  return request<WireProjectCrewProfile>(
    "PUT",
    `/api/crew/projects/${q(projectId)}/profile`,
    body,
    signal,
  );
}

/** Deletes a project's saved Crew profile (`DELETE /api/crew/projects/{id}/profile`). */
export function deleteProjectCrewProfile(
  projectId: string,
  signal?: AbortSignal,
): Promise<WireProjectCrewProfile> {
  return request<WireProjectCrewProfile>(
    "DELETE",
    `/api/crew/projects/${q(projectId)}/profile`,
    undefined,
    signal,
  );
}

/** Probes a project for stack/checks/providers (`POST /api/crew/projects/{id}/profile/probe`). */
export function probeProjectCrewProfile(
  projectId: string,
  signal?: AbortSignal,
): Promise<SetupProbeProposal> {
  return request<SetupProbeProposal>(
    "POST",
    `/api/crew/projects/${q(projectId)}/profile/probe`,
    undefined,
    signal,
  );
}

/** Read channel snapshots for the sidebar in a single bounded request. */
export async function getThreadBotSummary(ids: readonly string[], signal?: AbortSignal): Promise<Record<string, ThreadBotsResponse>> {
  await Promise.resolve();
  const { threads } = await request<{ threads: Record<string, ThreadBotsResponse> }>(
    "GET",
    `/api/crew/threads/bots-summary?ids=${q(ids.join(","))}`,
    undefined,
    signal,
    { share: true },
  );
  return threads;
}

/** Reads delegated bot summaries for a thread (`GET /api/crew/threads/{id}/bots`). */
export async function getThreadBots(
  threadId: string,
  signal?: AbortSignal,
  fresh = true,
): Promise<ThreadBotsResponse> {
  // Let a discarded mount cancel before starting transport. Explicit refreshes run immediately.
  if (!fresh) await Promise.resolve();
  return request<ThreadBotsResponse>(
    "GET",
    `/api/crew/threads/${q(threadId)}/bots`,
    undefined,
    signal,
    { share: true, fresh },
  );
}

/** A person starts a Team goal. Ordinary prompts never opt in through their text. */
export function startCrewGoal(threadId: string, prompt: string, expectedGoalId?: string): Promise<Run> {
  return request<Run>("POST", `/api/crew/threads/${q(threadId)}/goal/start`, { prompt, expected_goal_id: expectedGoalId });
}

export function controlCrewGoal(
  threadId: string,
  goalId: string,
  action: "pause" | "resume" | "stop",
): Promise<CrewGoal> {
  return request<CrewGoal>("POST", `/api/crew/threads/${q(threadId)}/goal`, { goal_id: goalId, action });
}

/** Routes a message through the thread channel router (`POST /api/crew/threads/{id}/channel/post`). */
export function postThreadChannel(
  threadId: string,
  body: ThreadPostRequest,
  signal?: AbortSignal,
): Promise<ThreadPostDecision> {
  return request<ThreadPostDecision>(
    "POST",
    `/api/crew/threads/${q(threadId)}/channel/post`,
    body,
    signal,
  );
}

/** Stops a single delegated bot on a thread (`POST /api/crew/threads/{id}/bots/{bot_id}/stop`). */
export function stopThreadBot(
  threadId: string,
  botId: string,
  signal?: AbortSignal,
): Promise<ThreadBotsResponse> {
  return request<ThreadBotsResponse>(
    "POST",
    `/api/crew/threads/${q(threadId)}/bots/${q(botId)}/stop`,
    undefined,
    signal,
  );
}

/** Stops all delegated bots and clears queued bot work on a thread (`POST /api/crew/threads/{id}/stop-all`). */
export function stopAllThreadBots(
  threadId: string,
  signal?: AbortSignal,
): Promise<ThreadBotsResponse> {
  return request<ThreadBotsResponse>(
    "POST",
    `/api/crew/threads/${q(threadId)}/stop-all`,
    undefined,
    signal,
  );
}

/** Sets or clears (`null`) a thread's Chief communication mode override (`PUT /api/crew/threads/{id}/comms-mode`). */
export function setThreadChiefCommsMode(
  threadId: string,
  mode: ChiefCommsMode | null,
  signal?: AbortSignal,
): Promise<ThreadBotsResponse> {
  const body: SetThreadChiefCommsMode = { mode };
  return request<ThreadBotsResponse>(
    "PUT",
    `/api/crew/threads/${q(threadId)}/comms-mode`,
    body,
    signal,
  );
}

export type ThreadChannelEventKind = "snapshot" | "update";

export interface ThreadChannelStreamHandlers {
  onSnapshot?: (event: ThreadChannelEvent, seq?: number) => void;
  onUpdate?: (event: ThreadChannelEvent, seq?: number) => void;
  onEvent?: (event: ThreadChannelEvent, kind: ThreadChannelEventKind, seq?: number) => void;
  /** An interrupted follow must establish a fresh snapshot before accepting transient events. */
  onReset?: () => void;
  onError?: (error: unknown) => void;
}

const STREAM_RETRY_BACKOFF_MS = [3000, 6000, 12000, 24000, 60000];

/**
 * Unified SSE frame parser that tracks `event:` and `data:` together per frame,
 * emitting only when `data:` lines are present so keep-alive (`:\n\n`) frames never desync event kinds.
 */
export class ThreadChannelSseParser {
  private buffer = "";
  private currentEvent?: ThreadChannelEventKind;
  private dataLines: string[] = [];

  push(chunk: string): Array<{ kind: ThreadChannelEventKind; data: string; explicit: boolean }> {
    this.buffer += chunk;
    const out: Array<{ kind: ThreadChannelEventKind; data: string; explicit: boolean }> = [];
    for (;;) {
      const match = /\r\n|\n|\r/.exec(this.buffer);
      if (!match) break;
      if (match[0] === "\r" && match.index === this.buffer.length - 1) break;
      const line = this.buffer.slice(0, match.index);
      this.buffer = this.buffer.slice(match.index + match[0].length);
      if (line === "") {
        if (this.dataLines.length > 0) {
          out.push({ kind: this.currentEvent ?? "update", explicit: !!this.currentEvent, data: this.dataLines.join("\n") });
        }
        this.dataLines = [];
        this.currentEvent = undefined;
      } else if (line.startsWith(":")) {
        continue;
      } else if (line.startsWith("event:")) {
        const raw = line.slice(6).trim();
        this.currentEvent = raw === "snapshot" || raw === "update" ? raw : undefined;
      } else if (line.startsWith("data:")) {
        const value = line.slice(5);
        this.dataLines.push(value.startsWith(" ") ? value.slice(1) : value);
      }
    }
    return out;
  }
}

function deliverToHandler(
  handlers: ThreadChannelStreamHandlers,
  event: ThreadChannelEvent,
  kind: ThreadChannelEventKind,
  seq?: number,
): void {
  if (kind === "snapshot") handlers.onSnapshot?.(event, seq);
  else handlers.onUpdate?.(event, seq);
  handlers.onEvent?.(event, kind, seq);
}

function parseMuxPayload(
  payload: unknown,
): { kind: ThreadChannelEventKind; event: ThreadChannelEvent } | null {
  if (typeof payload !== "object" || payload === null) return null;
  const record = payload as Record<string, unknown>;
  if ("event" in record && typeof record.event === "object" && record.event !== null) {
    const event = record.event as ThreadChannelEvent;
    if (record.kind === "snapshot" || record.kind === "update") return { kind: record.kind, event };
    return { kind: "update", event: { ...event, handoff: undefined } };
  }
  if (typeof record.thread_id === "string" && Array.isArray(record.bots)) {
    return { kind: "update", event: { ...(record as unknown as ThreadChannelEvent), handoff: undefined } };
  }
  return null;
}

interface SharedLegacyChannel {
  subscribers: Set<ThreadChannelStreamHandlers>;
  lastEvent: ThreadChannelEvent | null;
  stop: () => void;
}

const activeLegacyChannels = new Map<string, SharedLegacyChannel>();

/**
 * Legacy per-thread SSE stream (`GET /api/crew/threads/{id}/channel/stream`) used only when the
 * shared `/api/stream` hub is unavailable or does not advertise `crew-channel:`.
 * Deduplicates concurrent subscribers on the same `threadId` onto a single connection.
 */
function subscribeThreadChannelLegacy(
  threadId: string,
  handlers: ThreadChannelStreamHandlers,
): () => void {
  let shared = activeLegacyChannels.get(threadId);
  if (shared) {
    shared.subscribers.add(handlers);
    if (shared.lastEvent) deliverToHandler(handlers, shared.lastEvent, "snapshot");
  } else {
    const controller = new AbortController();
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let attempt = 0;
    const subscribers = new Set<ThreadChannelStreamHandlers>([handlers]);
    const entry: SharedLegacyChannel = {
      subscribers,
      lastEvent: null,
      stop: () => {
        controller.abort();
        if (retryTimer !== undefined) {
          clearTimeout(retryTimer);
          retryTimer = undefined;
        }
      },
    };
    activeLegacyChannels.set(threadId, entry);
    shared = entry;

    const dispatch = (raw: string, kind: ThreadChannelEventKind, explicit: boolean): boolean => {
      try {
        const parsed = JSON.parse(raw) as ThreadChannelEvent;
        if (!explicit) delete parsed.handoff;
        entry.lastEvent = parsed;
        for (const sub of [...entry.subscribers]) {
          deliverToHandler(sub, parsed, kind);
        }
        return true;
      } catch {
        // Ignore malformed SSE frames.
        return false;
      }
    };

    const connect = async () => {
      try {
        const response = await fetch(
          serviceUrl(`/api/crew/threads/${q(threadId)}/channel/stream`),
          {
            signal: controller.signal,
            credentials: "same-origin",
            headers: { ...authHeaders(), Accept: "text/event-stream" },
          },
        );
        if (!response.ok || !response.body) {
          if (response.status === 401 || response.status === 403 || response.status === 404) return;
          throw new Error(`Channel stream unavailable (${response.status})`);
        }
        const parser = new ThreadChannelSseParser();
        const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          for (const frame of parser.push(value)) {
            if (dispatch(frame.data, frame.kind, frame.explicit)) attempt = 0;
          }
        }
      } catch (error) {
        if (controller.signal.aborted) return;
        for (const sub of [...entry.subscribers]) sub.onError?.(error);
      }
      if (!controller.signal.aborted && activeLegacyChannels.get(threadId) === entry) {
        entry.lastEvent = null;
        for (const sub of entry.subscribers) sub.onReset?.();
        const delay = STREAM_RETRY_BACKOFF_MS[Math.min(attempt, STREAM_RETRY_BACKOFF_MS.length - 1)] ?? 60_000;
        attempt += 1;
        retryTimer = setTimeout(() => void connect(), delay);
      }
    };

    void connect();
  }

  const current = shared;
  let closed = false;
  return () => {
    if (closed) return;
    closed = true;
    current.subscribers.delete(handlers);
    if (current.subscribers.size === 0 && activeLegacyChannels.get(threadId) === current) {
      activeLegacyChannels.delete(threadId);
      current.stop();
    }
  };
}

/**
 * Subscribes to thread channel events, multiplexing over the shared window `streamHub`
 * (`topic: "crew-channel:<id>"`) when supported and falling back to a deduplicated per-thread
 * legacy SSE stream (`GET /api/crew/threads/{id}/channel/stream`) otherwise.
 */
export function subscribeThreadChannel(
  threadId: string,
  handlers: ThreadChannelStreamHandlers,
): () => void {
  let stopped = false;
  let attempt = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let stopActive: (() => void) | undefined;

  const connect = () => {
    if (retryTimer !== undefined) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
    if (stopped || stopActive) return;
    stopActive = followTopic(
      `crew-channel:${threadId}`,
      {
        frames: (payloads, seqs) => {
          if (stopped) return;
          for (let i = 0; i < payloads.length; i += 1) {
            const parsed = parseMuxPayload(payloads[i]);
            if (!parsed) continue;
            attempt = 0;
            const rawSeq = seqs?.[i];
            const seq = typeof rawSeq === "number" ? rawSeq : undefined;
            deliverToHandler(handlers, parsed.event, parsed.kind, seq);
          }
        },
        // Joining a topic always announces connecting. Only an interruption loses the snapshot.
        status: (status) => { if (!stopped && status === "down") handlers.onReset?.(); },
        resync: () => { if (!stopped) handlers.onReset?.(); },
        closed: (reason) => {
          stopActive = undefined;
          if (stopped) return;
          handlers.onReset?.();
          if (reason === "refused" || reason === "rate_limited") {
            stopActive = subscribeThreadChannelLegacy(threadId, handlers);
            return;
          }
          if (reason === "unauthorized" || reason === "forbidden" || reason === "not_found") {
            return;
          }
          handlers.onError?.(new Error(`Channel stream closed (${reason})`));
          const delay = STREAM_RETRY_BACKOFF_MS[Math.min(attempt, STREAM_RETRY_BACKOFF_MS.length - 1)] ?? 60_000;
          attempt += 1;
          retryTimer = setTimeout(() => {
            retryTimer = undefined;
            connect();
          }, delay);
        },
      },
      () => subscribeThreadChannelLegacy(threadId, handlers),
    );
  };

  connect();

  return () => {
    stopped = true;
    if (retryTimer !== undefined) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
    stopActive?.();
    stopActive = undefined;
  };
}

export type ThreadSessionRead =
  | { status: "ok"; data: ThreadSessionView }
  | { status: "unavailable" };

/**
 * Best-effort thread-scoped session view used by presence/motion reads. Unavailable when Crew
 * Preview is off or the read fails; never throws into a poll.
 */
export async function readCrewThreadSessionSafe(
  threadId: string,
  signal?: AbortSignal,
): Promise<ThreadSessionRead> {
  if (!useConnection.getState().crewPreview) return { status: "unavailable" };
  try {
    return {
      status: "ok",
      data: await request<ThreadSessionView>(
        "GET",
        `/api/crew/threads/${q(threadId)}/session`,
        undefined,
        signal,
        { share: true },
      ),
    };
  } catch {
    return { status: "unavailable" };
  }
}
/** Reads one project Crew bot's saved v2 selection record and its resolution. */
export function getBotSelection(
  projectId: string,
  botId: string,
  signal?: AbortSignal,
): Promise<BotSelectionView> {
  return request<BotSelectionView>(
    "GET",
    `/api/crew/projects/${q(projectId)}/bots/${q(botId)}/selection`,
    undefined,
    signal,
  );
}

/** Saves one project Crew bot's v2 selection record (validated against the live model list). */
export function putBotSelection(
  projectId: string,
  botId: string,
  selection: SelectionRecord,
  signal?: AbortSignal,
): Promise<BotSelectionView> {
  return request<BotSelectionView>(
    "PUT",
    `/api/crew/projects/${q(projectId)}/bots/${q(botId)}/selection`,
    { selection },
    signal,
  );
}

/** Clears one project Crew bot's v2 record so its legacy fields resolve again. */
export function deleteBotSelection(
  projectId: string,
  botId: string,
  signal?: AbortSignal,
): Promise<BotSelectionView> {
  return request<BotSelectionView>(
    "DELETE",
    `/api/crew/projects/${q(projectId)}/bots/${q(botId)}/selection`,
    undefined,
    signal,
  );
}

/** Reads one global default-roster bot's saved v2 selection record and its resolution. */
export function getGlobalBotSelection(botId: string, signal?: AbortSignal): Promise<BotSelectionView> {
  return request<BotSelectionView>(
    "GET",
    `/api/crew/settings/default-roster/bots/${q(botId)}/selection`,
    undefined,
    signal,
  );
}

/** Saves one global default-roster bot's v2 selection record. */
export function putGlobalBotSelection(
  botId: string,
  selection: SelectionRecord,
  signal?: AbortSignal,
): Promise<BotSelectionView> {
  return request<BotSelectionView>(
    "PUT",
    `/api/crew/settings/default-roster/bots/${q(botId)}/selection`,
    { selection },
    signal,
  );
}

/** Clears one global default-roster bot's v2 record so its legacy fields resolve again. */
export function deleteGlobalBotSelection(botId: string, signal?: AbortSignal): Promise<BotSelectionView> {
  return request<BotSelectionView>(
    "DELETE",
    `/api/crew/settings/default-roster/bots/${q(botId)}/selection`,
    undefined,
    signal,
  );
}
