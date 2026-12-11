import { Square } from "lucide-react";
import { useState } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { BotFace, useCrewProfiles } from "../../crew";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  botStatusLabelOf,
  isDelegatedBotLive,
} from "./botMapping";
import "./crewThread.css";

/** Inline delegation card showing each active delegated bot row; clicking opens its Bot Session drawer. */
export function ThreadDelegationCard({
  bots,
  worktreeByBotId,
  onSelectBot,
  onStopAll,
}: {
  bots: readonly DelegatedBotSummary[];
  worktreeByBotId?: Readonly<Record<string, string | null | undefined>>;
  onSelectBot: (botId: string) => void;
  onStopAll?: () => Promise<unknown> | void;
}) {
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const [stoppingAll, setStoppingAll] = useState(false);
  const delegated = bots.filter((bot) => bot.bot_id !== "chief");
  if (delegated.length === 0) return null;
  const hasLiveBots = delegated.some(isDelegatedBotLive);

  const handleStopAll = () => {
    if (!onStopAll || stoppingAll) return;
    setStoppingAll(true);
    void Promise.resolve(onStopAll())
      .catch(() => undefined)
      .finally(() => setStoppingAll(false));
  };

  return (
    <div className="crew-delcard" role="region" aria-label="Delegated bots">
      {onStopAll && hasLiveBots ? (
        <div className="crew-delhead">
          <span className="crew-delhead-title">Delegated bots</span>
          <button
            type="button"
            className="crew-stop-all"
            disabled={stoppingAll}
            onClick={handleStopAll}
          >
            <Square size={11} aria-hidden="true" />
            <span>{stoppingAll ? "Stopping…" : "Stop all"}</span>
          </button>
        </div>
      ) : null}
      {delegated.map((bot) => {
        const role = botFaceRoleOf(bot.role, bot.bot_id);
        const state = botFaceStateOf(bot.state);
        const statusLabel = botStatusLabelOf(bot);
        const tone = botPillToneOf(bot.state, bot.last_error);
        const pillClass =
          tone === "err"
            ? "crew-fpill crew-fpill-err crew-fpill-end"
            : tone === "warn"
              ? "crew-fpill crew-fpill-warn crew-fpill-end"
              : tone === "idle"
                ? "crew-fpill crew-fpill-idle crew-fpill-end"
                : "crew-fpill crew-fpill-end";
        const rawWorktree = worktreeByBotId?.[bot.bot_id] ?? bot.worktree ?? null;
        const worktree =
          rawWorktree && (/^(\/|[A-Za-z]:[\\/])/.test(rawWorktree))
            ? (rawWorktree.split(/[\\/]/).filter(Boolean).pop() ?? rawWorktree)
            : rawWorktree;
        return (
          <button
            key={bot.bot_id}
            type="button"
            className="crew-delrow"
            onClick={() => onSelectBot(bot.bot_id)}
          >
            <BotFace role={role} state={state} size={24} halo animated={animated} />
            <span className="crew-delrow-name">{bot.bot_name}</span>
            {bot.active_task_id ? (
              <span className="crew-delrow-task">{bot.active_task_id}</span>
            ) : null}
            {worktree ? <span className="crew-worktree-pill">{worktree}</span> : null}
            <span className={pillClass}>
              <i className={botDotClassOf(role, bot.state)} aria-hidden="true" />
              {statusLabel}
            </span>
          </button>
        );
      })}
    </div>
  );
}
