import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { BotFace, useCrewProfiles } from "../../crew";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  botStatusLabelOf,
} from "./botMapping";
import "./crewThread.css";

/** Inline delegation card showing each active delegated bot row; clicking opens its Bot Session drawer. */
export function ThreadDelegationCard({
  bots,
  worktreeByBotId,
  onSelectBot,
}: {
  bots: readonly DelegatedBotSummary[];
  worktreeByBotId?: Readonly<Record<string, string | null | undefined>>;
  onSelectBot: (botId: string) => void;
}) {
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const delegated = bots.filter((bot) => bot.bot_id !== "chief");
  if (delegated.length === 0) return null;

  return (
    <div className="crew-delcard" role="region" aria-label="Delegated bots">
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
