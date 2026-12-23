import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { isDelegatedBotLive } from "../botMapping";
import type { StopRequest } from "./StopTaskDialog";
import { botAllStopKey, botStopKey, isPendingStop, runPendingStop, shouldConfirmStop } from "../../../crew";
import { markAllLiveHumanStops, markLiveHumanStop } from "./liveStop";

// Lock only actual writes. Opening or cancelling a confirmation never occupies a slot.
export function useBotStopDelivery() {
  return useCallback((thread: string, bot: string, send: () => Promise<unknown>) => {
    if (isPendingStop(botAllStopKey(thread))) return;
    const pending = runPendingStop(botStopKey(thread, bot), send);
    return pending === false ? undefined : pending;
  }, []);
}

function targetOf(bots: readonly DelegatedBotSummary[], botId: string) {
  const bot = bots.find((item) => item.bot_id === botId);
  return bot && isDelegatedBotLive(bot)
    ? JSON.stringify([bot.thread_id, bot.worker_thread_id, bot.active_task_id])
    : null;
}

type Confirmation = StopRequest & { threadId: string; botId?: string; target?: string };

/**
 * Extracted stop-routing hook for S2: Continuous policy queues a confirm; Finite/fallback/unknown stop
 * directly; an executed stop records the in-session human observation, and a pending stop is cleared
 * by Keep working/Escape. Kept pure of ThreadView so the gating/routing/live-mark paths are testable.
 */
export function useCrewStopQueue({
  threadId,
  bots,
  policy,
  stopBot,
  stopAll,
}: {
  threadId: string;
  bots: readonly DelegatedBotSummary[];
  policy?: CrewPolicyRead | null;
  stopBot: (botId: string) => Promise<unknown>;
  stopAll: () => Promise<unknown>;
}) {
  const confirmRequired = shouldConfirmStop(policy);
  const deliver = useBotStopDelivery();
  const [queued, setPendingStop] = useState<Confirmation | null>(null);
  const pendingStop = confirmRequired && queued?.threadId === threadId
    && (!queued.botId || queued.target === targetOf(bots, queued.botId)) ? queued : null;
  const current = useRef<Confirmation | null>(null);
  useLayoutEffect(() => {
    current.current = pendingStop;
    if (queued && !pendingStop) setPendingStop(null);
    return () => { current.current = null; };
  }, [queued, pendingStop]);

  const requestStopBot = useCallback(
    (botId: string, afterConfirmation?: () => void) => {
      if (isPendingStop(botAllStopKey(threadId))) return;
      const run = () => deliver(threadId, botId, async () => {
        const result = await stopBot(botId);
        markLiveHumanStop(threadId, botId);
        if (confirmRequired) afterConfirmation?.();
        return result;
      });
      if (!confirmRequired) return run();
      const target = targetOf(bots, botId);
      if (!target) return;
      const request: Confirmation = {
        threadId, botId, target, name: "delegated bot",
        run: () => current.current === request ? run() : undefined,
      };
      setPendingStop(request);
    },
    [bots, confirmRequired, deliver, stopBot, threadId],
  );
  const requestStopAll = useCallback(
    () => {
      if (isPendingStop(botAllStopKey(threadId))) return undefined;
      const run = () => {
        const pending = runPendingStop(botAllStopKey(threadId), () =>
          stopAll().then((res) => {
            markAllLiveHumanStops(threadId, bots.filter(isDelegatedBotLive).map((bot) => bot.bot_id));
            return res;
          }),
        );
        return pending === false ? undefined : pending;
      };
      if (!confirmRequired) return run();
      const request: Confirmation = {
        threadId, name: "delegated bots",
        run: () => current.current === request ? run() : undefined,
      };
      setPendingStop(request);
      return undefined;
    },
    [bots, confirmRequired, stopAll, threadId],
  );
  const clearPendingStop = useCallback(() => setPendingStop(null), []);

  return { confirmRequired, pendingStop, requestStopBot, requestStopAll, clearPendingStop };
}
