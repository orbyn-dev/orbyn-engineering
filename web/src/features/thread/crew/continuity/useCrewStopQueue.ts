import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { isDelegatedBotLive } from "../botMapping";
import type { StopRequest } from "./StopTaskDialog";
import { botAllStopKey, botStopKey, isPendingStop, markAllLiveHumanStops, markLiveHumanStop, runPendingStop, shouldConfirmStop } from "../../../crew";

// Lock only actual writes. Opening or cancelling a confirmation never occupies a slot.
export function useBotStopDelivery() {
  return useCallback((thread: string, bot: string, send: () => Promise<unknown>) => {
    if (isPendingStop(botAllStopKey(thread))) return;
    const pending = runPendingStop(botStopKey(thread, bot), send);
    return pending === false ? undefined : pending;
  }, []);
}

function stopTarget(bot: DelegatedBotSummary) {
  return JSON.stringify([bot.bot_id, bot.thread_id, bot.worker_thread_id, bot.active_task_id, bot.attempt_id]);
}

function targetOf(bots: readonly DelegatedBotSummary[], botId: string) {
  const bot = bots.find((item) => item.bot_id === botId);
  return bot && isDelegatedBotLive(bot) ? stopTarget(bot) : null;
}

// Stop all acts on the live set at delivery. A reorder is harmless, a new attempt is not.
function allTargets(bots: readonly DelegatedBotSummary[]) {
  const targets = bots.filter(isDelegatedBotLive).map(stopTarget);
  return targets.length ? JSON.stringify(targets.sort()) : null;
}

type Confirmation = StopRequest & { threadId: string; botId?: string; target: string };

/**
 * Extracted stop-routing hook: Continuous policy queues a confirm; an unknown/missing policy stops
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
    && queued.target === (queued.botId ? targetOf(bots, queued.botId) : allTargets(bots)) ? queued : null;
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
        threadId, botId, target,
        run: () => current.current === request ? run() : undefined,
      };
      setPendingStop(request);
    },
    [bots, confirmRequired, deliver, stopBot, threadId],
  );
  const requestStopAll = useCallback(
    () => {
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
      const target = allTargets(bots);
      if (!target) return;
      const request: Confirmation = {
        threadId, target,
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
