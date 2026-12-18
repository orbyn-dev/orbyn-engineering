import { useCallback, useState } from "react";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { isDelegatedBotLive } from "../botMapping";
import type { StopRequest } from "./StopTaskDialog";
import { shouldConfirmStop } from "./continuityCopy";
import { markAllLiveHumanStops, markLiveHumanStop } from "./liveStop";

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
  const [pendingStop, setPendingStop] = useState<StopRequest | null>(null);

  const requestStopBot = useCallback(
    (botId: string) => {
      const run = () => stopBot(botId).then((res) => { markLiveHumanStop(threadId, botId); return res; });
      if (!confirmRequired) return run();
      setPendingStop({ name: "delegated bot", run });
      return undefined;
    },
    [confirmRequired, stopBot, threadId],
  );
  const requestStopAll = useCallback(
    () => {
      const run = () => stopAll().then((res) => {
        markAllLiveHumanStops(threadId, bots.filter(isDelegatedBotLive).map((bot) => bot.bot_id));
        return res;
      });
      if (!confirmRequired) return run();
      setPendingStop({ name: "delegated bots", run });
      return undefined;
    },
    [bots, confirmRequired, stopAll, threadId],
  );
  const clearPendingStop = useCallback(() => setPendingStop(null), []);

  return { confirmRequired, pendingStop, requestStopBot, requestStopAll, clearPendingStop };
}
