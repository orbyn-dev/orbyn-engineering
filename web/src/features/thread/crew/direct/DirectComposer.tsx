import { useCallback, useEffect, useMemo, useState, type KeyboardEvent } from "react";
import { ApiFailure } from "../../../../api/client";
import type { BotSessionState } from "../../../../generated/BotSessionState";
import type { DirectBotAction } from "../../../../generated/DirectBotAction";
import type { DirectBotMessageRequest } from "../../../../generated/DirectBotMessageRequest";
import { panelOverlays, useLayoutWidth } from "../../../../lib/useLayout";
import { useConnectionKind } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { postDirectBotMessage } from "../session/sessionViewApi";
import { addToChiefDraft } from "./chiefDraft";
import {
  botDirectModel,
  directActionLabel,
  directDraftKey,
  directStatusCopy,
  newClientMessageId,
  type DirectRecipient,
} from "./directModel";
import {
  addDirectFailure,
  directFailureKey,
  getDirectDraft,
  removeDirectFailure,
  setDirectDraft,
  useDirectDraft,
  useDirectFailures,
  type DirectFailure,
} from "./directStore";
import { useDirectMessages } from "./useDirectMessages";
import "./direct.css";

export interface DirectComposerProps {
  threadId: string;
  projectId: string;
  botId: string;
  botName: string;
  botState: BotSessionState;
  /** True when the worker has a worker thread, so Continue can resume an eligible session. */
  hasSession: boolean;
  workerThreadId?: string | null;
  attemptId?: string | null;
  onStop?: (botId: string) => void;
  onRefreshBots?: () => void;
  onSent?: (text: string) => void;
}

/**
 * Direct bot composer: the recipient is chosen before typing and shown on Send. Drafts are kept
 * independently per project, parent thread, recipient, bot, worker session and attempt; the Chief
 * route carries an addressed citation into the existing Chief composer instead of posting itself.
 */
export function DirectComposer({
  threadId,
  projectId,
  botId,
  botName,
  botState,
  hasSession,
  workerThreadId,
  attemptId,
  onStop,
  onRefreshBots,
  onSent,
}: DirectComposerProps) {
  const [recipient, setRecipient] = useState<DirectRecipient>("direct");
  const [sending, setSending] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const layout = useLayoutWidth();
  const closeOnAsk = layout === "phone" || panelOverlays(layout);
  const connection = useConnectionKind();
  const offline = connection !== null;
  const model = useMemo(() => botDirectModel(botName, botState, hasSession), [botName, botState, hasSession]);
  const draftKey = directDraftKey({ projectId, parentThreadId: threadId, recipient, botId, workerThreadId, attemptId });
  const [draft, setDraft] = useDirectDraft(draftKey);
  const failureStoreKey = directFailureKey(threadId, botId);
  const failures = useDirectFailures(failureStoreKey);
  const deliveries = useDirectMessages(threadId, botId, botState + ":" + (workerThreadId ?? ""));

  useEffect(() => {
    setRecipient("direct");
    setNotice(null);
    setSending(false);
  }, [botId, threadId]);

  const trimmed = draft.trim();
  const chief = recipient === "chief";
  const directReadOnly = model.readOnly && !chief;
  const primaryLabel = chief
    ? (trimmed ? "Ask Chief about " + botName : "Ask Chief about history")
    : model.primaryLabel;
  const canSubmit = !sending && !offline && (chief || (trimmed.length > 0 && model.primary !== null));
  const ariaLabel = chief ? "Ask Chief about " + botName : model.ariaLabel;
  const placeholder = chief ? "Ask Chief about " + botName + "…" : model.placeholder;
  const enterHint = chief
    ? (trimmed ? "Enter: Ask Chief about " + botName : "Enter: Ask Chief about history")
    : model.enterHint;
  const hint = chief
    ? "Goes to Chief of Staff with " + botName + "'s context. Review and send it in the Chief draft."
    : model.statusLine;
  const offlineCopy = connection === "offline"
    ? "Offline · your message stays in this draft and is not rerouted."
    : connection === "service-down"
      ? "The Orbyn service isn't answering · your message stays in this draft and is not rerouted."
      : null;

  const askChief = useCallback((overrideText?: string) => {
    const text = (overrideText ?? draft).trim();
    const citation = text ? "About " + botName : botName + " · history";
    const added = addToChiefDraft({
      parentThreadId: threadId,
      projectId,
      botName,
      workerThreadId,
      citation,
      text,
      closePanel: closeOnAsk,
    });
    if (!added) {
      setNotice("Couldn't add this to the Chief draft. Open the parent conversation and try again.");
      return;
    }
    if (recipient === "chief") setDraft("");
    setNotice(text
      ? "Added to your Chief draft · review and send it there. Nothing was sent to " + botName + "."
      : "Added a citation to your Chief draft · nothing was sent to " + botName + ".");
  }, [botName, closeOnAsk, draft, projectId, recipient, setDraft, threadId, workerThreadId]);

  const runSend = useCallback(async (text: string, action: DirectBotAction, clientMessageId: string, replaceFailureKey?: string) => {
    setSending(true);
    setNotice(null);
    if (replaceFailureKey) removeDirectFailure(failureStoreKey, replaceFailureKey);
    const keyAtSend = draftKey;
    try {
      const body: DirectBotMessageRequest = {
        project_id: projectId,
        client_message_id: clientMessageId,
        text,
        action,
      };
      const response = await postDirectBotMessage(threadId, botId, body);
      const status = response.message.status;
      if (status === "queued" || status === "accepted" || status === "delivered") {
        setNotice(directStatusCopy(status, action, botName, response.message.reason).detail);
        if (getDirectDraft(keyAtSend) === text) setDirectDraft(keyAtSend, "");
        onSent?.(text);
        onRefreshBots?.();
        return;
      }
      // The bot did not take the message. Keep the newer text if the person typed more meanwhile.
      const current = getDirectDraft(keyAtSend);
      if (current === "" || current === text) setDirectDraft(keyAtSend, text);
      addDirectFailure(failureStoreKey, {
        key: clientMessageId,
        clientMessageId,
        text,
        action,
        status: status === "declined" ? "declined" : "uncertain",
        reason: response.message.reason ?? null,
        retry: status === "declined" ? "same-id" : "new-id",
      });
      onRefreshBots?.();
    } catch (failure) {
      const message = failure instanceof ApiFailure ? failure.message : "Couldn't reach the Orbyn service.";
      // A request that never answered may or may not have reached the service: keep the same id so
      // a retry replays a recorded message instead of sending it twice.
      const current = getDirectDraft(keyAtSend);
      if (current === "" || current === text) setDirectDraft(keyAtSend, text);
      addDirectFailure(failureStoreKey, {
        key: clientMessageId,
        clientMessageId,
        text,
        action,
        status: "uncertain",
        reason: message + " Retrying uses the same message id, so a received message is not sent again.",
        retry: "same-id",
      });
    } finally {
      setSending(false);
      deliveries.refresh();
    }
  }, [botId, botName, deliveries, draftKey, failureStoreKey, onRefreshBots, onSent, projectId, threadId]);

  const submit = useCallback((action: DirectBotAction | "chief") => {
    if (action === "chief") {
      askChief();
      return;
    }
    const text = draft.trim();
    if (!text || sending || offline || model.primary === null) return;
    // Reuse a durable id when this exact text and action was declined or left unanswered.
    const existing = failures.find((entry) => entry.text === text && entry.action === action && entry.retry === "same-id");
    void runSend(text, action, existing?.clientMessageId ?? newClientMessageId(), existing?.key);
  }, [askChief, draft, failures, model.primary, offline, runSend, sending]);

  const retry = useCallback((failure: DirectFailure) => {
    if (sending || offline) return;
    const id = failure.retry === "same-id" ? failure.clientMessageId : newClientMessageId();
    void runSend(failure.text, failure.action, id, failure.key);
  }, [offline, runSend, sending]);

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    event.preventDefault();
    if (recipient === "chief") {
      if (!sending && !offline) askChief();
      return;
    }
    if (canSubmit && model.primary) submit(model.primary);
  };

  const serverRows = deliveries.messages
    .filter((message) => !failures.some((entry) => entry.clientMessageId === message.client_message_id))
    .slice(-4)
    .reverse();

  const recipientSwitch = (
    <div className="crew-recipient" role="radiogroup" aria-label={"Recipient for this message"}>
      <span className="crew-recipient-label">Recipient</span>
      <button
        type="button"
        role="radio"
        aria-checked={recipient === "direct"}
        className={"crew-recipient-option" + (recipient === "direct" ? " active" : "")}
        onClick={() => setRecipient("direct")}
      >
        Message {botName} directly
      </button>
      <button
        type="button"
        role="radio"
        aria-checked={recipient === "chief"}
        className={"crew-recipient-option" + (recipient === "chief" ? " active" : "")}
        onClick={() => setRecipient("chief")}
      >
        Ask Chief about {botName}
      </button>
      <span className="crew-recipient-hint">
        {recipient === "direct"
          ? "Sends once to " + botName + "; no Chief turn."
          : "Goes to Chief of Staff with " + botName + "'s context."}
      </span>
    </div>
  );

  return (
    <div className="crew-direct-composer" role="group" aria-label={"Message " + botName}>
      {recipientSwitch}
      {directReadOnly ? (
        <div className="crew-direct-readonly" role="note">
          <p>{model.statusLine} Viewing this transcript starts no run.</p>
          <div className="crew-direct-actions">
            <Button small tone="primary" disabled={offline} onClick={() => askChief("")}>
              Ask Chief about history
            </Button>
          </div>
        </div>
      ) : (
        <>
          {failures.length > 0 || serverRows.length > 0 ? (
            <div className="crew-delivery" role="list" aria-label="Delivery status" aria-live="polite">
              {failures.map((failure) => {
                const copy = directStatusCopy(failure.status === "declined" ? "declined" : "uncertain", failure.action, botName, failure.reason);
                return (
                  <div key={failure.key} role="listitem" className="crew-delivery-row" data-status={failure.status}>
                    <span className={"crew-direct-pill " + copy.tone}>{copy.label}</span>
                    <span className="crew-delivery-text">
                      {directActionLabel(failure.action)} · {failure.text}
                    </span>
                    <small>{copy.detail}</small>
                    <button type="button" className="crew-direct-link" disabled={sending || offline} onClick={() => retry(failure)}>
                      {failure.retry === "same-id" ? "Retry" : "Send again"}
                    </button>
                  </div>
                );
              })}
              {serverRows.map((message) => {
                const copy = directStatusCopy(message.status, message.action, botName, message.reason);
                return (
                  <div key={message.id} role="listitem" className="crew-delivery-row" data-status={message.status}>
                    <span className={"crew-direct-pill " + copy.tone}>{copy.label}</span>
                    <span className="crew-delivery-text">
                      {directActionLabel(message.action)}{message.status === "declined" && message.reason ? " · " + message.reason : ""}
                    </span>
                    <small>{copy.detail}</small>
                  </div>
                );
              })}
            </div>
          ) : null}
          {notice ? <p className="crew-direct-notice" role="status" aria-live="polite">{notice}</p> : null}
          {offlineCopy ? <p className="crew-direct-offline" role="status">{offlineCopy}</p> : null}
          <div className="composer-box crew-direct-box">
            <textarea
              aria-label={ariaLabel}
              rows={2}
              placeholder={placeholder}
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={onKeyDown}
              disabled={offline}
            />
            <div className="tools">
              <span className="crew-direct-hint">{hint}</span>
              <span className="grow" />
              {model.canStop && onStop ? (
                <button type="button" className="crew-direct-stop" onClick={() => onStop(botId)}>
                  Stop {botName}
                </button>
              ) : null}
              {!chief && model.secondary && model.secondaryLabel ? (
                <Button
                  small
                  tone="secondary"
                  disabled={!trimmed || sending || offline}
                  onClick={() => submit(model.secondary ?? "send")}
                >
                  {model.secondaryLabel}
                </Button>
              ) : null}
              <Button
                small
                tone="primary"
                disabled={!canSubmit}
                busy={sending}
                onClick={() => submit(chief ? "chief" : model.primary ?? "send")}
              >
                {primaryLabel}
              </Button>
            </div>
          </div>
          <div className="crew-direct-foot">
            <span>
              {chief
                ? "Addressed to Chief of Staff · lands in your Chief draft"
                : "Direct to " + botName + " · sends once · no Chief turn"}
            </span>
            <span className="grow" />
            <span>{enterHint}</span>
          </div>
          <p className="crew-direct-note">
            Attachments stay in the Chief composer; direct messages cannot carry files yet. Changing the recipient never moves a draft or attachment.
          </p>
        </>
      )}
    </div>
  );
}
