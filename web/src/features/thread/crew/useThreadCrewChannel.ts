import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import type { ThreadChannelState } from "../../../generated/ThreadChannelState";
import type { ThreadPostDecision } from "../../../generated/ThreadPostDecision";
import type { ThreadPostRequest } from "../../../generated/ThreadPostRequest";
import {
  getThreadBots,
  postThreadChannel,
  refreshNeedsYou,
  stopAllThreadBots,
  stopThreadBot,
  subscribeThreadChannel,
  useCrewFlag,
} from "../../crew";

export interface ThreadCrewChannel {
  bots: DelegatedBotSummary[];
  channelState: ThreadChannelState;
  selectedBotId: string | null;
  setSelectedBotId: (botId: string | null) => void;
  postToChannel: (body: ThreadPostRequest) => Promise<ThreadPostDecision>;
  stopBot: (botId: string) => Promise<ThreadBotsResponse>;
  stopAll: () => Promise<ThreadBotsResponse>;
  refresh: () => void;
  waitingCount: number;
}

function pausedIdsOf(bots: readonly DelegatedBotSummary[]): string {
  return bots
    .filter((bot) => bot.state === "paused")
    .map((bot) => bot.bot_id)
    .sort()
    .join(",");
}

/**
 * Subscribes to `GET /api/crew/threads/{id}/bots` + SSE `channel/stream` when Crew Preview is active.
 * Refreshes the shared `NeedsYou` inbox & sidebar badge whenever any bot enters/exits `paused` ("Waiting on you").
 */
export function useThreadCrewChannel(
  threadId: string,
  enabledOverride?: boolean,
): ThreadCrewChannel {
  const crewFlag = useCrewFlag();
  const enabled = enabledOverride ?? crewFlag;
  const [bots, setBots] = useState<DelegatedBotSummary[]>([]);
  const [channelState, setChannelState] = useState<ThreadChannelState>("idle");
  const [selectedBotId, setSelectedBotId] = useState<string | null>(null);
  const lastPausedRef = useRef<string>("");
  const refreshAbortRef = useRef<AbortController | null>(null);

  const applyBots = useCallback((nextBots: DelegatedBotSummary[], nextState: ThreadChannelState) => {
    const nextPaused = pausedIdsOf(nextBots);
    if (nextPaused !== lastPausedRef.current) {
      lastPausedRef.current = nextPaused;
      refreshNeedsYou();
    }
    setBots(nextBots);
    setChannelState(nextState);
  }, []);

  const refresh = useCallback(() => {
    if (!enabled) return;
    refreshAbortRef.current?.abort();
    const abort = new AbortController();
    refreshAbortRef.current = abort;
    void getThreadBots(threadId, abort.signal)
      .then((res) => {
        if (!abort.signal.aborted) applyBots(res.bots, res.state);
      })
      .catch(() => undefined);
  }, [enabled, threadId, applyBots]);

  useEffect(() => {
    setSelectedBotId(null);
    lastPausedRef.current = "";
    refreshAbortRef.current?.abort();
    refreshAbortRef.current = null;
    if (!enabled) {
      setBots([]);
      setChannelState("idle");
      return;
    }

    const abort = new AbortController();
    void getThreadBots(threadId, abort.signal)
      .then((res) => {
        if (!abort.signal.aborted) applyBots(res.bots, res.state);
      })
      .catch(() => undefined);

    const stop = subscribeThreadChannel(threadId, {
      onSnapshot: (event) => applyBots(event.bots, event.state),
      onUpdate: (event) => applyBots(event.bots, event.state),
    });

    return () => {
      abort.abort();
      refreshAbortRef.current?.abort();
      refreshAbortRef.current = null;
      stop();
    };
  }, [threadId, enabled, applyBots]);

  const postToChannel = useCallback(
    async (body: ThreadPostRequest): Promise<ThreadPostDecision> => {
      const decision = await postThreadChannel(threadId, body);
      applyBots(decision.delegated_bots, decision.state);
      return decision;
    },
    [threadId, applyBots],
  );

  const stopBot = useCallback(
    async (botId: string): Promise<ThreadBotsResponse> => {
      const res = await stopThreadBot(threadId, botId);
      applyBots(res.bots, res.state);
      return res;
    },
    [threadId, applyBots],
  );

  const stopAll = useCallback(async (): Promise<ThreadBotsResponse> => {
    const res = await stopAllThreadBots(threadId);
    applyBots(res.bots, res.state);
    return res;
  }, [threadId, applyBots]);

  const waitingCount = useMemo(
    () => bots.filter((bot) => bot.state === "paused").length,
    [bots],
  );

  return {
    bots,
    channelState,
    selectedBotId,
    setSelectedBotId,
    postToChannel,
    stopBot,
    stopAll,
    refresh,
    waitingCount,
  };
}
