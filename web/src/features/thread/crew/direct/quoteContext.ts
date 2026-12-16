/** Which bot replies can be quoted into a chosen bot's direct draft, and which bot is chosen. */
import { createContext, useContext } from "react";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";

export interface CrewQuoteTarget {
  botId: string;
  botName: string;
  /** False when the bot is retired/read-only or no longer in this conversation's live bots. */
  available: boolean;
}

export interface CrewQuoteContextValue {
  threadId: string;
  projectId: string;
  /** The thread's live bot summaries; a result for a bot outside this list cannot be quoted to. */
  bots: readonly DelegatedBotSummary[];
  /** The bot explicitly chosen by an open/selected bot pane; null when the person hasn't chosen one. */
  chosenBot: CrewQuoteTarget | null;
  openBotTab: (botId: string) => void;
}

export const CrewQuoteContext = createContext<CrewQuoteContextValue | null>(null);

export function useCrewQuoteContext(): CrewQuoteContextValue | null {
  return useContext(CrewQuoteContext);
}

/** A bot can receive a quote only while it is live in this conversation and not retired/read-only. */
export function liveBotTarget(bots: readonly DelegatedBotSummary[], botId: string): CrewQuoteTarget | null {
  const live = bots.find((bot) => bot.bot_id === botId || bot.worker_thread_id === botId);
  if (!live) return null;
  return { botId: live.bot_id, botName: live.bot_name, available: live.state !== "retired" };
}
