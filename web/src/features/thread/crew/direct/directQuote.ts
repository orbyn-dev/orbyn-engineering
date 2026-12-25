/** Addressed quote from a bot reply into an explicitly chosen bot's direct draft. */
import { CHIP_EXCERPT_LIMIT } from "../../../../product/composer/composerContext";
import { botTabId, useUi } from "../../../../product/state/ui";
import { chiefAddressTarget } from "./chiefDraft";
import { getDirectDraft, getDirectQuote, requestDirectComposerFocus, setDirectDraft, setDirectQuote, type DirectQuote } from "./directStore";
import type { DirectRecipient } from "./directModel";

/** Quote metadata stored beside one bot's direct draft. The author is the replied-to bot; the target is the draft's bot. */
export interface QuoteReplyInput {
  projectId: string;
  parentThreadId: string;
  targetBotId: string;
  targetBotName: string;
  targetRole?: string | null;
  /** False when the target bot is retired, gone from this conversation or otherwise unable to take a direct message. */
  targetAvailable: boolean;
  /** Defaults to the direct recipient: a quote never lands in the Chief route or another bot's draft. */
  recipient?: DirectRecipient;
  reply: {
    text: string;
    at?: string | null;
    authorId?: string;
    authorName?: string;
    authorRole?: string | null;
  };
  /** Open the target bot's pane; false keeps the current pane. */
  openPane?: boolean;
}

export type QuoteReplyResult =
  | { ok: true; key: string; quote: DirectQuote }
  | { ok: false; message: string };

/** Project + parent thread + recipient + target bot: the same isolation boundary as a direct draft, minus the worker/attempt. */
export function directQuoteKey(input: { projectId: string; parentThreadId: string; recipient: DirectRecipient; botId: string }): string {
  return [input.projectId, input.parentThreadId, "quote", input.recipient, input.botId].join("|");
}

/** Local 24-hour HH:MM of the quoted reply (or now when it has no usable timestamp). */
export function quoteClock(at: string | null | undefined): string {
  const date = at ? new Date(at) : new Date();
  const when = Number.isNaN(date.getTime()) ? new Date() : date;
  return new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", hour12: false }).format(when);
}

/** One-line excerpt carried in the chip and the prompt; surrogate pairs are never split at the limit. */
export function quoteExcerpt(text: string): string {
  return text.replace(/\s+/g, " ").trim().slice(0, CHIP_EXCERPT_LIMIT).replace(/[\uD800-\uDBFF]$/, "");
}

/** The honest refusal: nothing opened, nothing inserted, the draft (and every other draft) untouched. */
export function quoteUnavailableMessage(botName: string): string {
  return `Couldn’t quote to ${botName}: this bot isn’t available in this conversation. Your draft was not changed.`;
}

export function quoteChipHeader(quote: DirectQuote): string {
  return [quote.authorName, quote.authorRole, quoteClock(quote.at)].filter((part): part is string => Boolean(part && part.trim())).join(" · ");
}

export function quoteChipExcerpt(quote: DirectQuote): string {
  return `“${quote.text}”`;
}

/** How the quote reaches the bot: an attributed blockquote above what the person typed. */
export function directQuoteBlock(quote: DirectQuote): string {
  return `> ${quoteChipHeader(quote)}\n> “${quote.text}”`;
}

/** The prompt sent to the bot: the quote block, then the typed draft (which is never modified). */
export function directPromptWithQuote(draft: string, quote: DirectQuote | null | undefined): string {
  if (!quote) return draft;
  const typed = draft.trim();
  const block = directQuoteBlock(quote);
  return typed ? `${block}\n\n${typed}` : block;
}

/**
 * Quote a bot reply into an explicitly chosen bot's direct draft. Revalidates the parent conversation and the
 * target bot; inserts the quote beside the existing draft text (never clobbers it, never sends), opens/focuses
 * that bot's pane and returns the honest refusal when the bot is unavailable.
 */
export function quoteReplyToBot(input: QuoteReplyInput): QuoteReplyResult {
  const targetName = input.targetBotName.trim() || input.targetBotId.trim();
  if (!input.targetAvailable || !input.targetBotId.trim() || !targetName) {
    return { ok: false, message: quoteUnavailableMessage(targetName || "that bot") };
  }
  if (!chiefAddressTarget(input.parentThreadId, input.projectId)) {
    return { ok: false, message: quoteUnavailableMessage(targetName) };
  }
  const excerpt = quoteExcerpt(input.reply.text);
  if (!excerpt) {
    return { ok: false, message: `Couldn’t quote to ${targetName}: that reply has no text to quote. Your draft was not changed.` };
  }
  const quote: DirectQuote = {
    authorId: (input.reply.authorId ?? input.targetBotId).trim() || input.targetBotId,
    authorName: (input.reply.authorName ?? targetName).trim() || targetName,
    authorRole: input.reply.authorRole ?? input.targetRole ?? null,
    at: (input.reply.at ?? "").trim() || new Date().toISOString(),
    text: excerpt,
  };
  const recipient = input.recipient ?? "direct";
  const key = directQuoteKey({ projectId: input.projectId, parentThreadId: input.parentThreadId, recipient, botId: input.targetBotId });
  setDirectQuote(key, quote);
  if (input.openPane !== false) useUi.getState().openPanelTab(botTabId(input.targetBotId));
  requestDirectComposerFocus(input.parentThreadId, input.targetBotId);
  return { ok: true, key, quote };
}

/** On a confirmed send, clear only what was actually sent: newer text or a newly attached quote stays. */
export function settleDirectSend(draftKey: string, quoteKey: string, sent: string): void {
  const currentDraft = getDirectDraft(draftKey);
  const currentQuote = getDirectQuote(quoteKey);
  if (directPromptWithQuote(currentDraft.trim(), currentQuote) === sent) {
    if (currentDraft) setDirectDraft(draftKey, "");
    if (currentQuote) setDirectQuote(quoteKey, null);
  } else if (!currentQuote && currentDraft.trim() === sent) {
    setDirectDraft(draftKey, "");
  }
}

/** On a refused send, restore only the typed text if no newer text was typed; a quote chip stays for retry. */
export function restoreFailedDirectDraft(draftKey: string, sent: string, typedAtSend: string): void {
  const current = getDirectDraft(draftKey);
  if (typedAtSend === "") {
    if (current === sent) setDirectDraft(draftKey, "");
  } else if (current === "" || current === sent || current === typedAtSend) {
    setDirectDraft(draftKey, typedAtSend);
  }
}
