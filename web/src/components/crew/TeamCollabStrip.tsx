import type { JSX } from "react";
import { StatusPill, type StatusPillTone } from "../../ui/native";
import {
  BOT_FACE_SPECS,
  NativeBotFace,
  type BotFaceRole,
  type BotFaceState,
} from "./NativeBotFace";

export interface TeamCollabBot {
  id: string;
  name: string;
  role: BotFaceRole;
  state: BotFaceState;
  statusLabel?: string;
  active?: boolean;
}

export interface TeamCollabHandoff {
  from: string;
  to: string;
  label: string;
}

export interface TeamCollabStripProps {
  bots: readonly TeamCollabBot[];
  handoff?: TeamCollabHandoff | null;
  onSelectBot?: (bot: TeamCollabBot) => void;
  ariaLabel?: string;
  className?: string;
}

const STATE_PILL_TONE: Readonly<Record<BotFaceState, StatusPillTone>> = {
  idle: "idle",
  thinking: "purple",
  coding: "working",
  reviewing: "done",
  waiting: "waiting",
  done: "done",
  failed: "failed",
};

const ROLE_LABELS: Readonly<Record<BotFaceRole, string>> = {
  chief: "Chief",
  builder: "Builder",
  reviewer: "Reviewer",
  researcher: "Researcher",
};

export function TeamCollabStrip({
  bots,
  handoff,
  onSelectBot,
  ariaLabel = "Crew collaboration",
  className,
}: TeamCollabStripProps): JSX.Element {
  const classes = className ? `crew-collab-strip ${className}` : "crew-collab-strip";

  return (
    <section className={classes} aria-label={ariaLabel} data-pinned="true">
      <div className="crew-collab-bots" role="list">
        {bots.map((bot) => {
          const pillLabel = bot.statusLabel ?? BOT_FACE_SPECS[bot.state].label;
          const tone = STATE_PILL_TONE[bot.state];
          return (
            <div key={bot.id} role="listitem" className="crew-collab-bot-item">
              <button
                type="button"
                className="crew-collab-bot"
                data-bot-id={bot.id}
                data-role={bot.role}
                data-state={bot.state}
                data-active={bot.active ? "true" : undefined}
                aria-pressed={Boolean(bot.active)}
                onClick={() => onSelectBot?.(bot)}
              >
                <NativeBotFace
                  state={bot.state}
                  role={bot.role}
                  size={22}
                  decorative
                />
                <span className="crew-collab-bot-name">{bot.name}</span>
                <span className="crew-collab-bot-role">{ROLE_LABELS[bot.role]}</span>
                <StatusPill tone={tone} label={pillLabel} />
              </button>
            </div>
          );
        })}
      </div>

      {handoff ? (
        <div
          className="crew-collab-handoff"
          role="status"
          aria-live="polite"
          data-handoff-from={handoff.from}
          data-handoff-to={handoff.to}
        >
          <span>{handoff.from}</span>
          <span className="crew-collab-handoff-track" aria-hidden="true">
            <span className="crew-collab-handoff-dot" />
          </span>
          <span>{handoff.to}</span>
          <span className="crew-collab-handoff-label">{handoff.label}</span>
        </div>
      ) : null}
    </section>
  );
}
