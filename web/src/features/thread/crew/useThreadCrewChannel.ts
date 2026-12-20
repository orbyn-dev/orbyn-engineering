import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { handoffWindow, type LiveHandoff } from "./liveHandoff";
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
  const appliedSeqRef = useRef<number>(0);
  const hasSseSnapshotRef = useRef<boolean>(false);
  const sseEpochRef = useRef<number>(0);
  const initialRead = useRef<ThreadBotsResponse | null>(null);
  // The thread whose channel this instance currently holds. A hidden keep-alive screen keeps its
  // state: when its effects run again on show, the same thread resumes without clearing bots.
  const heldThread = useRef<string | null>(null);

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
    const startedEpoch = sseEpochRef.current;
    const startedSeq = appliedSeqRef.current;
    const startedSnapshot = hasSseSnapshotRef.current;
    void getThreadBots(threadId, abort.signal, fresh)
      .then((res) => {
        if (abort.signal.aborted) return;
        if (!fresh) initialRead.current = res;
        setGoalSnapshot(res);
        if (
          sseEpochRef.current !== startedEpoch
          || appliedSeqRef.current > startedSeq
          || (!startedSnapshot && hasSseSnapshotRef.current)
        ) {
          return;
        }
        applyBots(res.bots, res.state);
      })
      .catch(() => undefined);
  }, [enabled, threadId, applyBots]);

  useEffect(() => {
    const resuming = enabled && heldThread.current === threadId;
    if (!resuming) {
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
    let timer: number | undefined;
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
        if (!active || event.thread_id !== threadId || timer !== undefined) return;
        const opening = kind === "snapshot" && sseEpochRef.current === 1 && Date.now() - mountedAt < 300;
        timer = window.setTimeout(() => {
          timer = undefined;
          // An empty opening snapshot echoes the mount read. Any intervening event, reconnect,
          // live goal or missing answer still needs an authoritative goal refresh.
          const read = initialRead.current;
          if (opening && !interrupted && sseEpochRef.current === 1 && read?.thread_id === threadId
              && !read.goal && read.state === event.state && !read.bots.length && !event.bots.length) return;
          refresh();
        }, 300);
      },
    });

    return () => {
      active = false;
      window.clearTimeout(timer);
      refreshAbortRef.current?.abort();
      refreshAbortRef.current = null;
      stop();
    };
  }, [threadId, enabled, applyBots, refresh]);

  const stopBot = useCallback(
    async (botId: string): Promise<ThreadBotsResponse> => {
      const res = await stopThreadBot(threadId, botId);
      setGoalSnapshot(res);
      applyBots(res.bots, res.state);
      return res;
    },
    [threadId, applyBots],
  );

  const stopAll = useCallback(async (): Promise<ThreadBotsResponse> => {
    const res = await stopAllThreadBots(threadId);
    setGoalSnapshot(res);
    applyBots(res.bots, res.state);
    return res;
  }, [threadId, applyBots]);

  const waitingCount = useMemo(
    () => bots.filter((bot) => isBotWaitingApproval(bot)).length,
    [bots],
  );

  return {
    bots,
    handoff: enabled && handoff?.threadId === threadId ? handoff : undefined,
    goal: enabled && goalSnapshot?.thread_id === threadId ? goalSnapshot.goal : null,
    policy: enabled && goalSnapshot?.thread_id === threadId ? goalSnapshot.policy ?? null : null,
    goalStatus: enabled && goalSnapshot?.thread_id === threadId ? goalSnapshot.goal_status ?? null : null,
    channelState,
    selectedBotId,
    setSelectedBotId,
    stopBot,
    stopAll,
    refresh,
    waitingCount,
  };
}
