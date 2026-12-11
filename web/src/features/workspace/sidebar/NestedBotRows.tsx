import { ChevronRight } from "lucide-react";
import { routeHref } from "../../../product/state/route";
import { BotFace, BotStatusPill } from "../../crew";
import type { DelegatedBotSummary } from "./threadBots";
import "./nestedBots.css";

export interface NestedBotRowsProps {
  threadTitle: string;
  bots: readonly DelegatedBotSummary[];
  focusedBotId: string | null;
  onSelect(bot: DelegatedBotSummary): void;
}

export function NestedBotRows({ threadTitle, bots, focusedBotId, onSelect }: NestedBotRowsProps) {
  if (bots.length === 0) return null;
  return (
    <ul className="sb-nbots" role="group" aria-label={`Delegated bots for ${threadTitle}`}>
      {bots.map((bot) => {
        const isFocused = focusedBotId === bot.id;
        return (
          <li key={bot.id} className="sb-nbot-item">
            <a
              className="sb-nbot"
              href={routeHref({ name: "thread", id: bot.parentThreadId })}
              draggable={false}
              aria-current={isFocused ? "true" : undefined}
              data-state={bot.state}
              onClick={(event) => {
                if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                onSelect(bot);
              }}
            >
              <BotFace
                role={bot.role}
                state={bot.state}
                size={16}
                shape={bot.role === "custom" ? bot.shape : undefined}
                color={bot.role === "custom" ? bot.color : undefined}
                halo={false}
                phaseSeed={bot.id}
              />
              <span className="sb-nbot-name">{bot.name}</span>
              <BotStatusPill
                compact
                role={bot.role}
                state={bot.state}
                label={bot.statusLabel}
                muted={bot.muted}
                phaseSeed={bot.id}
              />
            </a>
          </li>
        );
      })}
    </ul>
  );
}

export function SetupTeamRow({ projectName }: { projectName: string }) {
  return (
    <a
      className="sb-setup-row"
      href={routeHref({ name: "settings", section: "crew" })}
      aria-label={`Set up team for ${projectName}`}
    >
      <span className="sb-setup-label">Set up team</span>
      <ChevronRight size={12} aria-hidden />
    </a>
  );
}
