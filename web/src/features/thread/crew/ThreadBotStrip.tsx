import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { useUi } from "../../../product/state/ui";
import { useConnectionKind } from "../../../product/state/connection";
import type { LiveHandoff } from "./liveHandoff";
import { useStripHandoff } from "./useStripHandoff";
import { BotFace, useCrewProfiles } from "../../crew";
import { botBadgeClassOf, botFaceRoleOf, botFaceStateOf, botStatusLabelOf } from "./botMapping";
import "./crewThread.css";

/** Compact Bot Face Strip in the thread TopBar; clicking a bot toggles its Session drawer. */
export function ThreadBotStrip({
  bots,
  handoff,
  selectedBotId,
  onSelectBot,
}: {
  handoff?: LiveHandoff;
  bots: readonly DelegatedBotSummary[];
  selectedBotId: string | null;
  onSelectBot: (botId: string | null) => void;
}) {
  const profileMotion = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const uiMotion = useUi((state) => state.botAnimations && state.botAnimMode !== "off");
  const connection = useConnectionKind();
  const animated = profileMotion && uiMotion && !connection;
  const { root, reaction } = useStripHandoff(bots, handoff, animated);
  const delegated = bots.filter((bot) => bot.bot_id.trim().toLowerCase() !== "chief");
  if (delegated.length === 0) return null;

  return (
    <div ref={root} className="crew-strip" role="group" aria-label="Active bots">
      {delegated.map((bot) => {
        const role = botFaceRoleOf(bot.role, bot.bot_id);
        const state = botFaceStateOf(bot);
        const statusLabel = botStatusLabelOf(bot);
        const selected = selectedBotId === bot.bot_id;
        return (
          <button
            key={bot.bot_id}
            type="button"
            className={selected ? "crew-sbot is-selected" : "crew-sbot"}
            aria-pressed={selected}
            aria-label={`${bot.bot_name} · ${statusLabel}`}
            title={`${bot.bot_name} · ${statusLabel}`}
            data-bot-strip-id={bot.bot_id}
            onClick={() => onSelectBot(selected ? null : bot.bot_id)}
          >
            <span className={botBadgeClassOf(role, bot)} aria-hidden="true" />
            <BotFace reaction={reaction(bot.bot_id)} role={role} state={state} size={28} halo animated={animated} phaseSeed={bot.bot_id} />
          </button>
        );
      })}
    </div>
  );
}
