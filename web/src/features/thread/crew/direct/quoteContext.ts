/** Which bot replies can be quoted into a chosen bot's direct draft, and which bot is chosen. */
import { createContext, useContext } from "react";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { quoteReplyToBot } from "./directQuote";
import { useUi } from "../../../../product/state/ui";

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

/** One message's "Quote to {bot}" action, built once per thread instead of a context hook per message row. */
export interface CrewQuoteAction {
  name: string;
  onQuote: (text: string, at?: string) => void;
  /** Available bot recipients when the person can choose a target from the visible Chief transcript. */
  targets?: readonly CrewQuoteTarget[];
  onQuoteTo?: (target: CrewQuoteTarget, text: string, at?: string) => void;
}

function quoteChiefReply(projectId: string, threadId: string, target: CrewQuoteTarget, text: string, at?: string): void {
  const result = quoteReplyToBot({
    projectId,
    parentThreadId: threadId,
    targetBotId: target.botId,
    targetBotName: target.botName,
    targetAvailable: target.available,
    reply: { text, at: at ?? new Date().toISOString(), authorId: "chief_of_staff", authorName: "Chief of Staff", authorRole: null },
  });
  if (!result.ok) useUi.getState().pushToast(result.message);
}

/** Quote a Chief reply into the chosen bot's own direct draft; the Chief draft and its citations stay. */
export function quoteToBotAction(
  projectId: string,
  threadId: string,
  target: CrewQuoteTarget | null,
  fallbackTargets: readonly CrewQuoteTarget[] = [],
): CrewQuoteAction | undefined {
  if (!threadId || !projectId) return undefined;
  if (target) {
    return {
      name: target.botName,
      onQuote: (text, at) => quoteChiefReply(projectId, threadId, target, text, at),
    };
  }
  if (fallbackTargets.length === 1) {
    const only = fallbackTargets[0]!;
    return {
      name: only.botName,
      onQuote: (text, at) => quoteChiefReply(projectId, threadId, only, text, at),
    };
  }
  if (fallbackTargets.length > 1) {
    return {
      name: "",
      onQuote: () => {},
      targets: fallbackTargets,
      onQuoteTo: (chosen, text, at) => quoteChiefReply(projectId, threadId, chosen, text, at),
    };
  }
  return undefined;
}

/** All live non-retired bots in this conversation that can receive a direct quote. */
export function availableBotTargets(bots: readonly DelegatedBotSummary[]): CrewQuoteTarget[] {
  return bots
    .filter((bot) => bot.state !== "retired")
    .map((bot) => ({ botId: bot.bot_id, botName: bot.bot_name, available: true }));
}

/** A bot can receive a quote only while it is live in this conversation and not retired/read-only. */
export function liveBotTarget(bots: readonly DelegatedBotSummary[], botId: string): CrewQuoteTarget | null {
  const live = bots.find((bot) => bot.bot_id === botId || bot.worker_thread_id === botId);
  if (!live) return null;
  return { botId: live.bot_id, botName: live.bot_name, available: live.state !== "retired" };
}
