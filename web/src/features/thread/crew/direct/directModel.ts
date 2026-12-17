import type { BotSessionState } from "../../../../generated/BotSessionState";
import type { DirectBotAction } from "../../../../generated/DirectBotAction";
import type { DirectBotMessage } from "../../../../generated/DirectBotMessage";
import type { DirectBotMessageStatus } from "../../../../generated/DirectBotMessageStatus";

/** Which route the bot pane's composer is addressed to. */
export type DirectRecipient = "direct" | "chief";

export type DirectMode = "running" | "queued" | "paused" | "dormant" | "retired";

export type DirectStatus = DirectBotMessageStatus | "error";

export interface DirectModel {
  mode: DirectMode;
  readOnly: boolean;
  canStop: boolean;
  /** The action Enter runs; null when the bot cannot accept a direct message. */
  primary: DirectBotAction | null;
  primaryLabel: string;
  /** An explicit second direct action (Queue while running, Send as new message when dormant with a session). */
  secondary: DirectBotAction | null;
  secondaryLabel: string | null;
  placeholder: string;
  ariaLabel: string;
  enterHint: string;
  statusLine: string;
}

/** Derives the truthful direct-message actions for one bot state. */
export function botDirectModel(name: string, state: BotSessionState, hasSession: boolean): DirectModel {
  switch (state) {
    case "acquiring":
    case "executing":
    case "compacting":
      return {
        mode: "running",
        readOnly: false,
        canStop: true,
        primary: "steer",
        primaryLabel: "Steer " + name,
        secondary: "queue",
        secondaryLabel: "Queue for " + name,
        placeholder: "Message " + name + " directly…",
        ariaLabel: "Message " + name,
        enterHint: "Enter: Steer " + name + " · Queue explicit · Stop separate",
        statusLine: "Working · steer the running turn or queue behind it.",
      };
    case "queued":
      return {
        mode: "queued",
        readOnly: false,
        canStop: false,
        primary: "queue",
        primaryLabel: "Queue for " + name,
        secondary: null,
        secondaryLabel: null,
        placeholder: "Message " + name + " directly…",
        ariaLabel: "Message " + name,
        enterHint: "Enter: Queue for " + name,
        statusLine: "Queued · a message waits behind the current queue.",
      };
    case "paused":
      return {
        mode: "paused",
        readOnly: false,
        canStop: false,
        primary: "continue",
        primaryLabel: "Continue " + name,
        secondary: null,
        secondaryLabel: null,
        placeholder: "Continue " + name + " with a new message…",
        ariaLabel: "Continue " + name,
        enterHint: "Enter: Continue " + name,
        statusLine: "Waiting on you · Continue resumes this paused session; a message cannot answer the pending approval.",
      };
    case "retired":
      return {
        mode: "retired",
        readOnly: true,
        canStop: false,
        primary: null,
        primaryLabel: "Read-only",
        secondary: null,
        secondaryLabel: null,
        placeholder: "This session is read-only",
        ariaLabel: "Message " + name,
        enterHint: "",
        statusLine: "Retired · read-only. Ask Chief about its history; viewing starts no run.",
      };
    default:
      if (hasSession) {
        return {
          mode: "dormant",
          readOnly: false,
          canStop: false,
          primary: "continue",
          primaryLabel: "Continue " + name,
          secondary: "send",
          secondaryLabel: "Send as new message",
          placeholder: "Continue " + name + " with a new message…",
          ariaLabel: "Continue " + name,
          enterHint: "Enter: Continue " + name,
          statusLine: "Stopped or finished · Continue resumes the same eligible session; a replacement attempt is never used automatically.",
        };
      }
      return {
        mode: "dormant",
        readOnly: false,
        canStop: false,
        primary: "send",
        primaryLabel: "Send to " + name,
        secondary: null,
        secondaryLabel: null,
        placeholder: "Message " + name + " directly…",
        ariaLabel: "Message " + name,
        enterHint: "Enter: Send to " + name,
        statusLine: "No session yet · a direct message starts one without a Chief turn.",
      };
  }
}

/** Draft keys are independent per project, parent thread, recipient, bot, worker session and attempt. */
export function directDraftKey(input: {
  projectId: string;
  parentThreadId: string;
  recipient: DirectRecipient;
  botId: string;
  workerThreadId?: string | null;
  attemptId?: string | null;
}): string {
  return [
    input.projectId,
    input.parentThreadId,
    input.recipient,
    input.botId,
    input.workerThreadId || "no-session",
    input.attemptId || "no-attempt",
  ].join("|");
}

/** The reason a removed queued message carries from the service. */
export const REMOVED_BEFORE_START_REASON = "Removed before it started.";

/**
 * The service's literal reason prefix when a direct message could not be dispatched before any
 * run started (`crew_send_direct_bot_message` dispatch failure). A failed attempt to acquire a
 * bot session before launch records `declined` with a free-form failure reason instead, so only
 * this exact prefix is treated as a not-started row; removed rows keep their own exact reason and
 * run-admission failures stay `uncertain`.
 */
export const DISPATCH_FAILED_REASON_PREFIX = "The message was not dispatched: ";

/** W10's record-derived failure code; old rows without one fall back to the dispatch reason prefix. */
export function directReasonCodeOf(message: unknown): string | null {
  if (!message || typeof message !== "object") return null;
  const raw = (message as { reason_code?: unknown }).reason_code;
  const code = typeof raw === "string" ? raw.trim() : "";
  return code.length > 0 ? code : null;
}

/** The honest UI failure kind, preferring W10's reason_code and falling back to the dispatch reason prefix. */
export function directFailureKind(status: DirectStatus, reason?: string | null, reasonCode?: string | null): "not-started" | null {
  if (reasonCode) return reasonCode === "not_dispatched" ? "not-started" : null;
  if (status !== "declined") return null;
  const note = reason?.trim() ?? "";
  return note.startsWith(DISPATCH_FAILED_REASON_PREFIX) ? "not-started" : null;
}

/**
 * True only while a queued message is still waiting in the FIFO with its current prompt readable.
 * A queued row without queued_text has been picked up (or its queue item cannot be read), so it
 * offers no Edit/Remove controls.
 */
export function isEditableQueuedMessage(message: DirectBotMessage): boolean {
  return message.status === "queued" && typeof message.queued_text === "string" && message.queued_text.trim().length > 0;
}

/**
 * Merges a server-confirmed message (from the PATCH/DELETE response) over the polled copy. The
 * newer timestamp wins; on equal timestamps a non-queued polled state (for example accepted)
 * supersedes a queued confirmed copy, and otherwise the confirmed copy wins.
 */
export function mergeConfirmedMessage(live: DirectBotMessage, confirmed: DirectBotMessage): DirectBotMessage {
  const liveAt = Date.parse(live.updated_at);
  const confirmedAt = Date.parse(confirmed.updated_at);
  if (!Number.isFinite(confirmedAt) || !Number.isFinite(liveAt)) return mergeConfirmedFields(live, confirmed);
  if (confirmedAt > liveAt) return mergeConfirmedFields(live, confirmed);
  if (confirmedAt === liveAt) {
    if (live.status !== "queued" && confirmed.status === "queued") return live;
    return mergeConfirmedFields(live, confirmed);
  }
  return live;
}

/** The server omits queued_text when the item is no longer waiting; a spread would otherwise keep
 * the polled row's stale prompt. An absent confirmed prompt therefore clears it explicitly. */
function mergeConfirmedFields(live: DirectBotMessage, confirmed: DirectBotMessage): DirectBotMessage {
  const merged = { ...live, ...confirmed };
  if (typeof confirmed.queued_text !== "string" || confirmed.queued_text.length === 0) {
    merged.queued_text = null;
  }
  return merged;
}

export interface StatusCopy {
  label: string;
  tone: "good" | "wait" | "info" | "bad" | "muted";
  detail: string;
}

/** What a real acknowledgment means for one direct message. */
export function directStatusCopy(status: DirectStatus, action: DirectBotAction, name: string, reason?: string | null, reasonCode?: string | null): StatusCopy {
  const note = reason?.trim() || null;
  switch (status) {
    case "queued":
      return { label: "Queued", tone: "wait", detail: (action === "continue" ? "Continue for " : "Queued for ") + name + " · waiting for the bot slot." };
    case "accepted":
      return { label: "Accepted", tone: "info", detail: "Accepted for " + name + " · waiting for the run to start." };
    case "delivered":
      return { label: "Delivered", tone: "good", detail: action === "steer" ? "Delivered to " + name + "'s running turn." : "Delivered to " + name + "." };
    case "declined":
      if (directFailureKind(status, note, reasonCode) === "not-started") {
        return { label: "Not started", tone: "bad", detail: "Not started · " + (note ?? "The message was not dispatched.") };
      }
      return { label: "Declined", tone: "bad", detail: note ? "Declined · " + note : "Declined by " + name + " before dispatch." };
    case "uncertain":
      return { label: "Uncertain", tone: "wait", detail: note ? "Delivery uncertain · " + note : "Delivery uncertain · the bot may have received it. Check the conversation before sending again." };
    default:
      return { label: "Not sent", tone: "bad", detail: note ? note : "Not delivered · the service did not answer." };
  }
}

export function directActionLabel(action: DirectBotAction): string {
  switch (action) {
    case "send":
      return "Send";
    case "queue":
      return "Queue";
    case "steer":
      return "Steer";
    case "continue":
      return "Continue";
  }
}

/** A fresh durable id for one message; a retry reuses the id kept with the pending failure. */
export function newClientMessageId(): string {
  const cryptoApi = typeof globalThis.crypto !== "undefined" ? globalThis.crypto : undefined;
  if (cryptoApi && typeof cryptoApi.randomUUID === "function") return "cmsg-" + cryptoApi.randomUUID();
  return "cmsg-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 10);
}