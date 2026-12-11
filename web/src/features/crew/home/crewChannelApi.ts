import { authHeaders, request } from "../../../api/client";
import { serviceUrl } from "../../../api/origin";
import type { CrewGlobalSettings } from "../../../generated/CrewGlobalSettings";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../generated/ProjectCrewProfile";
import type { SetupProbeProposal } from "../../../generated/SetupProbeProposal";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import type { ThreadChannelEvent } from "../../../generated/ThreadChannelEvent";
import type { ThreadPostDecision } from "../../../generated/ThreadPostDecision";
import type { ThreadPostRequest } from "../../../generated/ThreadPostRequest";

export type {
  CrewGlobalSettings,
  SetupProbeProposal,
  ThreadBotsResponse,
  ThreadChannelEvent,
  ThreadPostDecision,
  ThreadPostRequest,
  WireProjectCrewProfile,
};

const q = encodeURIComponent;

/** Reads persisted global Crew defaults (`GET /api/crew/settings`). */
export function getCrewSettings(signal?: AbortSignal): Promise<CrewGlobalSettings> {
  return request<CrewGlobalSettings>("GET", "/api/crew/settings", undefined, signal);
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
): Promise<WireProjectCrewProfile> {
  return request<WireProjectCrewProfile>(
    "GET",
    `/api/crew/projects/${q(projectId)}/profile`,
    undefined,
    signal,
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

/** Reads delegated bot summaries for a thread (`GET /api/crew/threads/{id}/bots`). */
export function getThreadBots(
  threadId: string,
  signal?: AbortSignal,
): Promise<ThreadBotsResponse> {
  return request<ThreadBotsResponse>(
    "GET",
    `/api/crew/threads/${q(threadId)}/bots`,
    undefined,
    signal,
  );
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

export type ThreadChannelEventKind = "snapshot" | "update";

export interface ThreadChannelStreamHandlers {
  onSnapshot?: (event: ThreadChannelEvent) => void;
  onUpdate?: (event: ThreadChannelEvent) => void;
  onEvent?: (event: ThreadChannelEvent, kind: ThreadChannelEventKind) => void;
  onError?: (error: unknown) => void;
}

const STREAM_RETRY_BACKOFF_MS = [3000, 6000, 12000, 24000, 60000];

/**
 * Unified SSE frame parser that tracks `event:` and `data:` together per frame,
 * emitting only when `data:` lines are present so keep-alive (`:\n\n`) frames never desync event kinds.
 */
export class ThreadChannelSseParser {
  private buffer = "";
  private currentEvent: ThreadChannelEventKind = "update";
  private dataLines: string[] = [];

  push(chunk: string): Array<{ kind: ThreadChannelEventKind; data: string }> {
    this.buffer += chunk;
    const out: Array<{ kind: ThreadChannelEventKind; data: string }> = [];
    for (;;) {
      const match = /\r\n|\n|\r/.exec(this.buffer);
      if (!match) break;
      if (match[0] === "\r" && match.index === this.buffer.length - 1) break;
      const line = this.buffer.slice(0, match.index);
      this.buffer = this.buffer.slice(match.index + match[0].length);
      if (line === "") {
        if (this.dataLines.length > 0) {
          out.push({ kind: this.currentEvent, data: this.dataLines.join("\n") });
        }
        this.dataLines = [];
        this.currentEvent = "update";
      } else if (line.startsWith(":")) {
        continue;
      } else if (line.startsWith("event:")) {
        const raw = line.slice(6).trim();
        this.currentEvent = raw === "snapshot" ? "snapshot" : "update";
      } else if (line.startsWith("data:")) {
        const value = line.slice(5);
        this.dataLines.push(value.startsWith(" ") ? value.slice(1) : value);
      }
    }
    return out;
  }
}

/**
 * Subscribes to `GET /api/crew/threads/{id}/channel/stream` SSE events.
 * Handles both `event: snapshot` and `event: update` with graceful cleanup on abort/unmount.
 */
export function subscribeThreadChannel(
  threadId: string,
  handlers: ThreadChannelStreamHandlers,
): () => void {
  const controller = new AbortController();
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let attempt = 0;

  const dispatch = (raw: string, kind: ThreadChannelEventKind): boolean => {
    try {
      const parsed = JSON.parse(raw) as ThreadChannelEvent;
      if (kind === "snapshot") handlers.onSnapshot?.(parsed);
      else handlers.onUpdate?.(parsed);
      handlers.onEvent?.(parsed, kind);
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
          if (dispatch(frame.data, frame.kind)) attempt = 0;
        }
      }
    } catch (error) {
      if (controller.signal.aborted) return;
      handlers.onError?.(error);
    }
    if (!controller.signal.aborted) {
      const delay = STREAM_RETRY_BACKOFF_MS[Math.min(attempt, STREAM_RETRY_BACKOFF_MS.length - 1)] ?? 60_000;
      attempt += 1;
      retryTimer = setTimeout(() => void connect(), delay);
    }
  };

  void connect();

  return () => {
    controller.abort();
    if (retryTimer !== undefined) clearTimeout(retryTimer);
  };
}
