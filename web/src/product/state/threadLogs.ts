import { useEffect } from "react";
import { create } from "zustand";
import type { ApiFailure } from "../../api/client";
import { followThread, type StreamStatus } from "../../api/sse";
import type { WireThreadEvent } from "../../api/types";
import { applyEvents, emptyLog } from "../timeline/projection";
import type { ThreadLog } from "../timeline/types";
import { engineById, useWorkspace } from "./workspace";
import { useUi } from "./ui";
import { permissionToasts } from "./healthToasts";
import { applySteerEvents } from "./steerMarks";

export interface LocalPrompt {
  runId: string;
  text: string;
}

interface ThreadLogState {
  logs: Record<string, ThreadLog>;
  streams: Record<string, { status: StreamStatus; failure: ApiFailure | null }>;
  /** Prompts accepted by the server, until the log carries them itself. */
  prompts: Record<string, LocalPrompt[]>;
  /** Bumped when the log says files may have changed. */
  diffVersion: Record<string, number>;
  /** Bumped when an engine refused a steer, so its text is back in the queue. */
  queueVersion: Record<string, number>;
  ingest(threadId: string, events: WireThreadEvent[]): void;
  setStream(threadId: string, status: StreamStatus, failure?: ApiFailure): void;
  addPrompt(threadId: string, prompt: LocalPrompt): void;
  /** Marks the checkout changed, for work that leaves no event in the log. */
  touchDiff(threadId: string): void;
  /** Forgets the held log, for a service whose log is another one: the replay from 0 fills it again. */
  forget(threadId: string): void;
}

const refreshesThread = (event: WireThreadEvent) =>
  event.event.type === "RUN_STARTED" ||
  event.event.type === "RUN_FINISHED" ||
  event.event.type === "RUN_ERROR" ||
  (event.event.type === "CUSTOM" && event.event.name === "thread.updated") ||
  (event.event.type === "ACTIVITY_SNAPSHOT" && event.event.activityType === "approval");

const touchesFiles = (event: WireThreadEvent) =>
  event.event.type === "RUN_FINISHED" ||
  event.event.type === "RUN_ERROR" ||
  (event.event.type === "ACTIVITY_SNAPSHOT" && event.event.activityType === "diff");

/** The engine refused a mid-turn message, so the service put it back in the queue. */
const refusedSteer = (event: WireThreadEvent) =>
  event.event.type === "CUSTOM" && event.event.name === "steer.failed";

export const useThreadLogs = create<ThreadLogState>((set, get) => ({
  logs: {},
  streams: {},
  prompts: {},
  diffVersion: {},
  queueVersion: {},
  ingest(threadId, events) {
    const log = get().logs[threadId] ?? emptyLog;
    const workspace = useWorkspace.getState();
    const thread = workspace.threads[threadId];
    const engineName = thread ? engineById(workspace.engines.data, thread.engine)?.name ?? null : null;
    const next = applyEvents(threadId, log, events, engineName);
    if (next === log) return;
    const previousSeq = log.lastSeq;
    const fresh = events.filter((event) => event.seq > previousSeq);
    set((state) => ({
      logs: { ...state.logs, [threadId]: next },
      diffVersion: fresh.some(touchesFiles)
        ? { ...state.diffVersion, [threadId]: (state.diffVersion[threadId] ?? 0) + 1 }
        : state.diffVersion,
      // A first replay needs nothing: the queue the screen already read holds the requeued text.
      queueVersion:
        previousSeq > 0 && fresh.some(refusedSteer)
          ? { ...state.queueVersion, [threadId]: (state.queueVersion[threadId] ?? 0) + 1 }
          : state.queueVersion,
    }));
    applySteerEvents(threadId, fresh);
    // Only news that arrives while the thread is open is announced, not a first replay.
    if (previousSeq > 0) for (const text of permissionToasts(fresh)) useUi.getState().pushToast(text);
    if (fresh.some(refreshesThread)) {
      const workspace = useWorkspace.getState();
      void workspace.refreshThread(threadId);
      void workspace.refreshApprovals();
    }
  },
  setStream(threadId, status, failure) {
    set((state) => ({
      streams: { ...state.streams, [threadId]: { status, failure: failure ?? null } },
    }));
  },
  forget(threadId) {
    set((state) => {
      const logs = { ...state.logs };
      delete logs[threadId];
      return { logs };
    });
  },
  touchDiff(threadId) {
    set((state) => ({ diffVersion: { ...state.diffVersion, [threadId]: (state.diffVersion[threadId] ?? 0) + 1 } }));
  },
  addPrompt(threadId, prompt) {
    set((state) => ({
      prompts: {
        ...state.prompts,
        [threadId]: [...(state.prompts[threadId] ?? []), prompt],
      },
    }));
  },
}));

/** Keeps the visible thread following its log. The held log resumes by seq. */
export function useThreadStream(threadId: string): void {
  useEffect(
    () =>
      followThread(threadId, {
        lastSeq: () => useThreadLogs.getState().logs[threadId]?.lastSeq ?? 0,
        onEvents: (events) => useThreadLogs.getState().ingest(threadId, events),
        onResync: () => useThreadLogs.getState().forget(threadId),
        onStatus: (status, failure) => useThreadLogs.getState().setStream(threadId, status, failure),
      }),
    [threadId],
  );
}
