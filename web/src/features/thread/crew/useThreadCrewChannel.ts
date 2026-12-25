import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { handoffWindow, type LiveHandoff } from "./liveHandoff";
import type { ChiefCommsDowngradeReason } from "../../../generated/ChiefCommsDowngradeReason";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import type { ThreadChannelState } from "../../../generated/ThreadChannelState";
import { useWorkspace } from "../../../product/state/workspace";
import {
  getThreadBots,
  isBotWaitingApproval,
  refreshNeedsYou,
  stopAllThreadBots,
  stopThreadBot,
  subscribeThreadChannel,
  useCrewFlag,
} from "../../crew";

export interface ThreadCrewChannel {
  handoff?: LiveHandoff;
  bots: DelegatedBotSummary[];
  goal?: ThreadBotsResponse["goal"];
  /** P0 A read projection for this thread's project; null when the project read failed. */
  policy?: ThreadBotsResponse["policy"];
  /** P0 A goal state/codes; null when no goal status was read. */
  goalStatus?: ThreadBotsResponse["goal_status"];
  chiefCommsMode?: ChiefCommsMode | null;
  effectiveChiefCommsMode?: ChiefCommsMode | null;
  chiefCommsDowngradeReason?: ChiefCommsDowngradeReason | null;
  applyChannelSnapshot: (snapshot: ThreadBotsResponse) => void;
  channelState: ThreadChannelState;
  selectedBotId: string | null;
  setSelectedBotId: (botId: string | null) => void;
  stopBot: (botId: string) => Promise<ThreadBotsResponse>;
  stopAll: () => Promise<ThreadBotsResponse>;
  refresh: () => void;
  waitingCount: number;
}

function waitingIdsOf(bots: readonly DelegatedBotSummary[]): string {
  return bots
    .filter((bot) => isBotWaitingApproval(bot))
    .map((bot) => bot.bot_id)
    .sort()
    .join(",");
}

function isUnauthorizedOrForbidden(error: unknown): boolean {
  return error instanceof ApiFailure && (error.status === 401 || error.status === 403);
}

/**
 * Subscribes to `GET /api/crew/threads/{id}/bots` + SSE `channel/stream` when Crew Preview is active.
 * Refreshes the shared `NeedsYou` inbox, approvals, and sidebar badges whenever any bot enters/exits
 * `paused` or approval-waiting ("Waiting on you" / "Waiting on approval").
 */
export function useThreadCrewChannel(
  threadId: string,
  enabledOverride?: boolean,
): ThreadCrewChannel {
  const crewFlag = useCrewFlag();
  const enabled = enabledOverride ?? crewFlag;
  const [handoff, setHandoff] = useState<LiveHandoff>();
  const [goalSnapshot, setGoalSnapshot] = useState<ThreadBotsResponse>();
  const [bots, setBots] = useState<DelegatedBotSummary[]>([]);
  const [channelState, setChannelState] = useState<ThreadChannelState>("idle");
  const [selectedBotId, setSelectedBotId] = useState<string | null>(null);
  const lastWaitingRef = useRef<string>("");
  const refreshAbortRef = useRef<AbortController | null>(null);
  const refreshTimerRef = useRef<number | undefined>(undefined);
  const appliedSeqRef = useRef<number>(0);
  const hasSseSnapshotRef = useRef<boolean>(false);
  const sseEpochRef = useRef<number>(0);
  const initialRead = useRef<ThreadBotsResponse | null>(null);
  // The thread whose channel this instance currently holds. A hidden keep-alive screen keeps its
  // state: when its effects run again on show, the same thread resumes without clearing bots.
  const heldThread = useRef<string | null>(null);
  const channelGenRef = useRef<number>(0);

  const applyBots = useCallback((nextBots: DelegatedBotSummary[], nextState: ThreadChannelState) => {
    const nextWaiting = waitingIdsOf(nextBots);
    if (nextWaiting !== lastWaitingRef.current) {
      lastWaitingRef.current = nextWaiting;
      refreshNeedsYou();
      void useWorkspace.getState().refreshApprovals();
    }
    setBots(nextBots);
    setChannelState(nextState);
  }, []);

  const refresh = useCallback((fresh = true) => {
    if (!enabled) return;
    refreshAbortRef.current?.abort();
    const abort = new AbortController();
    refreshAbortRef.current = abort;
    const startedGen = channelGenRef.current;
    const startedEpoch = sseEpochRef.current;
    const startedSeq = appliedSeqRef.current;
    const startedSnapshot = hasSseSnapshotRef.current;
    void getThreadBots(threadId, abort.signal, fresh)
      .then((res) => {
        if (
          abort.signal.aborted
          || heldThread.current !== threadId
          || channelGenRef.current !== startedGen
        ) {
          return;
        }
        if (!fresh) initialRead.current = res;
        if (
          sseEpochRef.current !== startedEpoch
          || appliedSeqRef.current > startedSeq
          || (!startedSnapshot && hasSseSnapshotRef.current)
        ) {
          return;
        }
        setGoalSnapshot(res);
        applyBots(res.bots, res.state);
      })
      .catch((error: unknown) => {
        if (
          abort.signal.aborted
          || heldThread.current !== threadId
          || channelGenRef.current !== startedGen
        ) {
          return;
        }
        if (isUnauthorizedOrForbidden(error)) {
          setHandoff(undefined);
          setSelectedBotId(null);
          setGoalSnapshot(undefined);
          applyBots([], "idle");
        }
      });
  }, [enabled, threadId, applyBots]);

  useEffect(() => {
    const resuming = enabled && heldThread.current === threadId;
    if (!resuming) {
      channelGenRef.current += 1;
      heldThread.current = enabled ? threadId : null;
      setHandoff(undefined);
      setSelectedBotId(null);
      lastWaitingRef.current = "";
      appliedSeqRef.current = 0;
      hasSseSnapshotRef.current = false;
      sseEpochRef.current = 0;
      setGoalSnapshot(undefined);
      setBots([]);
      setChannelState("idle");
    }
    refreshAbortRef.current?.abort();
    refreshAbortRef.current = null;
    if (!enabled) {
      return;
    }

    initialRead.current = null;
    const mountedAt = Date.now();
    refresh(false);
    const live = handoffWindow(threadId);
    let active = true;
    let interrupted = false;
    const reset = () => {
      if (!active) return;
      interrupted = true;
      live.reset();
      setHandoff(undefined);
    };
    const stop = subscribeThreadChannel(threadId, {
      onReset: reset,
      onError: reset,
      onSnapshot: (event, seq) => {
        if (!active || event.thread_id !== threadId) return;
        appliedSeqRef.current = typeof seq === "number" ? seq : 0;
        hasSseSnapshotRef.current = true;
        sseEpochRef.current += 1;
        live.snapshot(event);
        setHandoff(undefined);
        applyBots(event.bots, event.state);
      },
      onUpdate: (event, seq) => {
        if (!active || event.thread_id !== threadId) return;
        if (typeof seq === "number" && seq <= appliedSeqRef.current) return;
        if (typeof seq === "number") appliedSeqRef.current = seq;
        sseEpochRef.current += 1;
        const pair = live.update(event);
        if (pair) setHandoff(pair);
        applyBots(event.bots, event.state);
      },
      onEvent: (event, kind) => {
        if (!active || event.thread_id !== threadId || refreshTimerRef.current !== undefined) return;
        const opening = kind === "snapshot" && sseEpochRef.current === 1 && Date.now() - mountedAt < 300;
        refreshTimerRef.current = window.setTimeout(() => {
          refreshTimerRef.current = undefined;
          // An empty opening snapshot echoes the mount read. Any intervening event, reconnect,
          // live goal, policy, goal status or missing answer still needs an authoritative goal refresh.
          const read = initialRead.current;
          if (
            opening
            && !interrupted
            && sseEpochRef.current === 1
            && read?.thread_id === threadId
            && !read.goal
            && !read.policy
            && !read.goal_status
            && read.state === event.state
            && !read.bots.length
            && !event.bots.length
          ) {
            return;
          }
          refresh();
        }, 300);
      },
    });

    return () => {
      active = false;
      window.clearTimeout(refreshTimerRef.current);
      refreshTimerRef.current = undefined;
      refreshAbortRef.current?.abort();
      refreshAbortRef.current = null;
      stop();
    };
  }, [threadId, enabled, applyBots, refresh]);

  const applyStopResponse = useCallback(
    (
      res: ThreadBotsResponse,
      startedGen: number,
      startedEpoch: number,
      startedSeq: number,
      startedSnapshot: boolean,
    ) => {
      if (heldThread.current !== threadId || channelGenRef.current !== startedGen) {
        return;
      }
      if (
        sseEpochRef.current !== startedEpoch
        || appliedSeqRef.current > startedSeq
        || (!startedSnapshot && hasSseSnapshotRef.current)
      ) {
        if (refreshTimerRef.current !== undefined) {
          window.clearTimeout(refreshTimerRef.current);
          refreshTimerRef.current = undefined;
        }
        refresh(true);
        return;
      }
      setGoalSnapshot(res);
      applyBots(res.bots, res.state);
    },
    [threadId, applyBots, refresh],
  );

  const stopBot = useCallback(
    async (botId: string): Promise<ThreadBotsResponse> => {
      const startedGen = channelGenRef.current;
      const startedEpoch = sseEpochRef.current;
      const startedSeq = appliedSeqRef.current;
      const startedSnapshot = hasSseSnapshotRef.current;
      const res = await stopThreadBot(threadId, botId);
      applyStopResponse(res, startedGen, startedEpoch, startedSeq, startedSnapshot);
      return res;
    },
    [threadId, applyStopResponse],
  );

  const stopAll = useCallback(async (): Promise<ThreadBotsResponse> => {
    const startedGen = channelGenRef.current;
    const startedEpoch = sseEpochRef.current;
    const startedSeq = appliedSeqRef.current;
    const startedSnapshot = hasSseSnapshotRef.current;
    const res = await stopAllThreadBots(threadId);
    applyStopResponse(res, startedGen, startedEpoch, startedSeq, startedSnapshot);
    return res;
  }, [threadId, applyStopResponse]);

  const applyChannelSnapshot = useCallback(
    (snapshot: ThreadBotsResponse) => {
      if (snapshot.thread_id !== threadId) return;
      setGoalSnapshot(snapshot);
      applyBots(snapshot.bots, snapshot.state);
    },
    [threadId, applyBots],
  );

  const waitingCount = useMemo(
    () => bots.filter((bot) => isBotWaitingApproval(bot)).length,
    [bots],
  );

  const snapshot = enabled && goalSnapshot?.thread_id === threadId ? goalSnapshot : null;

  return {
    bots,
    handoff: enabled && handoff?.threadId === threadId ? handoff : undefined,
    goal: snapshot ? snapshot.goal : null,
    policy: snapshot ? snapshot.policy ?? null : null,
    goalStatus: snapshot ? snapshot.goal_status ?? null : null,
    chiefCommsMode: snapshot ? snapshot.chief_comms_mode ?? null : undefined,
    effectiveChiefCommsMode: snapshot ? snapshot.effective_chief_comms_mode ?? null : undefined,
    chiefCommsDowngradeReason: snapshot ? snapshot.chief_comms_downgrade_reason ?? null : undefined,
    applyChannelSnapshot,
    channelState,
    selectedBotId,
    setSelectedBotId,
    stopBot,
    stopAll,
    refresh,
    waitingCount,
  };
}
