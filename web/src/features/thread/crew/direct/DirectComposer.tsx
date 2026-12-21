import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { ApiFailure } from "../../../../api/client";
import type { BotSessionState } from "../../../../generated/BotSessionState";
import type { DirectBotAction } from "../../../../generated/DirectBotAction";
import type { DirectBotMessage } from "../../../../generated/DirectBotMessage";
import type { DirectBotMessageRequest } from "../../../../generated/DirectBotMessageRequest";
import { panelOverlays, useLayoutWidth } from "../../../../lib/useLayout";
import { useConnectionKind } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { AttachFilesButton } from "../../composer/attachments/AttachFilesButton";
import { editDirectBotMessage, postDirectBotMessage, removeDirectBotMessage } from "../session/sessionViewApi";
import { addToChiefDraft } from "./chiefDraft";
import { DIRECT_ATTACHMENT_REFUSAL_CODES, DIRECT_ATTACHMENT_STEER_COPY, directMessageAttachments, type DirectAttachmentCapabilities } from "./attachments/directAttachmentContract";
import { attachmentIdsOf, sameAttachmentIds, type DirectAttachmentMeta } from "./attachments/directAttachments";
import { DirectAttachmentArea } from "./attachments/DirectAttachmentArea";
import { DirectMessageAttachments } from "./attachments/DirectMessageAttachments";
import { DirectRecipientSwitch } from "./DirectRecipientSwitch";
import { directPromptWithQuote, directQuoteKey, restoreFailedDirectDraft, settleDirectSend } from "./directQuote";
import { DirectQuoteChip } from "./DirectQuoteChip";
import {
  botDirectModel,
  directActionLabel,
  directDraftKey,
  directFailureKind,
  directReasonCodeOf,
  directStatusCopy,
  isEditableQueuedMessage,
  mergeConfirmedMessage,
  newClientMessageId,
  REMOVED_BEFORE_START_REASON,
  type DirectRecipient,
} from "./directModel";
import {
  addDirectFailure,
  settleEdit,
  directFailureKey,
  currentEdit,
  useScopedEdits,
  removeDirectFailure,
  writeEdit,
  useDirectComposerFocus,
  useDirectDraft,
  useDirectFailures,
  useDirectQuote,
  type DirectFailure,
  type ScopedEdit,
} from "./directStore";
import { useDirectMessages } from "./useDirectMessages";
import { useDirectAttachmentCapability } from "./attachments/useDirectAttachmentCapability";
import { useDirectAttachments } from "./attachments/useDirectAttachments";
import { useDirectQuoteFocus } from "./useDirectQuoteFocus";
import "./direct.css";
type EditTarget = { id: string; draftKey: string; text: string; saved?: ScopedEdit };
const RESTORED_EDIT = "Message locked. Your edit is in the original bot draft.";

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
  recipientState?: [DirectRecipient, (next: DirectRecipient) => void];
  onStop?: (botId: string) => void;
  onRefreshBots?: () => void;
  onSent?: (text: string) => void;
  /** Test/preview override for W2's capability; undefined fetches the route, null means unknown. */
  attachmentCapability?: DirectAttachmentCapabilities | null;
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
  recipientState,
  onStop,
  onRefreshBots,
  onSent,
  attachmentCapability,
}: DirectComposerProps) {
  const localRecipient = useState<DirectRecipient>("direct");
  const [recipient, setRecipient] = recipientState ?? localRecipient;
  const [sending, setSending] = useState(false);
  const sendingRef = useRef(false);
  const scopeGenRef = useRef(0);
  const [notice, setNotice] = useState<string | null>(null);
  const fieldRef = useRef<HTMLTextAreaElement>(null);
  const layout = useLayoutWidth();
  const closeOnAsk = layout === "phone" || panelOverlays(layout);
  const connection = useConnectionKind();
  const offline = connection !== null;
  const model = useMemo(() => botDirectModel(botName, botState, hasSession), [botName, botState, hasSession]);
  const scope = { projectId, parentThreadId: threadId, botId, workerThreadId, attemptId };
  const directKey = directDraftKey({ ...scope, recipient: "direct" });
  const draftKey = recipient === "direct" ? directKey : directDraftKey({ ...scope, recipient });
  const [draft, setDraft] = useDirectDraft(draftKey);
  const queueEdits = useScopedEdits(directKey);
  // A quote is kept beside the bot's direct draft (never in the typed text, never in the Chief route).
  const quoteKey = directQuoteKey({ projectId, parentThreadId: threadId, recipient, botId });
  const [quote, setQuote] = useDirectQuote(quoteKey);
  const focusRequest = useDirectComposerFocus(threadId, botId);
  const failureStoreKey = directFailureKey(threadId, botId);
  const failures = useDirectFailures(failureStoreKey);
  const deliveries = useDirectMessages(threadId, botId, botState + ":" + (workerThreadId ?? ""));
  const capability = useDirectAttachmentCapability(threadId, botId, attachmentCapability);
  const attach = useDirectAttachments({ threadId, projectId, botId, botName, recipient, capability });
  const clearSentAttachments = attach.clearSent;
  // Queue edit/remove state. Nothing is applied to a row until the service answers; confirmed
  // copies from the PATCH/DELETE response are merged over the polled row by timestamp.
  // An edit belongs to the bot session in which it began, even if the recipient or attempt changes.
  const [editTarget, setEditTarget] = useState<EditTarget | null>(null);
  const editText = editTarget?.text ?? "";
  const [queueBusy, setQueueBusy] = useState<{ op: "edit" | "remove"; id: string } | null>(null);
  const [queueError, setQueueError] = useState<string | null>(null);
  const [queueOverrides, setQueueOverrides] = useState<Record<string, DirectBotMessage>>({});
  useEffect(() => {
    scopeGenRef.current += 1;
    sendingRef.current = false;
    setRecipient("direct");
    setNotice(null);
    setSending(false);
    setEditTarget(null);
    setQueueBusy(null);
    setQueueError(null);
    setQueueOverrides({});
    return () => { scopeGenRef.current += 1; };
  }, [botId, threadId, setRecipient]);
  useDirectQuoteFocus(focusRequest, fieldRef, setRecipient);

  const effectiveMessages = useMemo(
    () => deliveries.messages.map((message) => (queueOverrides[message.id] ? mergeConfirmedMessage(message, queueOverrides[message.id]!) : message)),
    [deliveries.messages, queueOverrides],
  );

  // An external transition (the queued item started, or another window removed it) closes the
  // editor. The typed edit is never dropped: it moves into an empty composer draft when possible
  // and is otherwise kept in the persisted per-message edit draft.
  useEffect(() => {
    // A pending PATCH owns recovery until it settles, even when polling sees pickup first.
    if (!editTarget || (queueBusy?.op === "edit" && queueBusy.id === editTarget.id)) return;
    const row = effectiveMessages.find((message) => message.id === editTarget.id);
    if (row && isEditableQueuedMessage(row)) return;
    setEditTarget(null);
    if (settleEdit(editTarget.saved, true)) setNotice(RESTORED_EDIT);
  }, [editTarget, effectiveMessages, queueBusy]);
  const trimmed = draft.trim();
  const chief = recipient === "chief";
  const directReadOnly = model.readOnly && !chief;
  const primaryLabel = chief
    ? (trimmed ? "Ask Chief about " + botName : "Ask Chief about history")
    : model.primaryLabel;
  const attachmentsReady = !attach.uploading && !attach.blockReason;
  const hasAttachments = attach.attachments.length > 0;
  const steerBlocked = !chief && model.primary === "steer" && hasAttachments;
  const canSubmit = !sending && !offline && (chief || ((trimmed.length > 0 || Boolean(quote)) && model.primary !== null && attachmentsReady && !steerBlocked));
  const ariaLabel = chief ? "Ask Chief about " + botName : model.ariaLabel;
  const placeholder = chief ? "Ask Chief about " + botName + "…" : model.placeholder;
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

  const runSend = useCallback(async (
    text: string,
    action: DirectBotAction,
    clientMessageId: string,
    replaceFailureKey?: string,
    typedAtSend: string = text,
    attachmentIdsAtSend: string[] = [],
    attachmentMetasAtSend: DirectAttachmentMeta[] = [],
  ) => {
    if (sendingRef.current) return;
    sendingRef.current = true;
    const sendScope = scopeGenRef.current;
    const keyAtSend = draftKey;
    const quoteKeyAtSend = quoteKey;
    try {
      setSending(true);
      setNotice(null);
      if (replaceFailureKey) removeDirectFailure(failureStoreKey, replaceFailureKey);
      const body: DirectBotMessageRequest = {
        project_id: projectId, client_message_id: clientMessageId, text, action,
        ...(attachmentIdsAtSend.length > 0 ? { attachment_ids: attachmentIdsAtSend } : {}),
      };
      const response = await postDirectBotMessage(threadId, botId, body);
      const status = response.message.status;
      const isCurrentScope = scopeGenRef.current === sendScope;
      if (status === "queued" || status === "accepted" || status === "delivered") {
        settleDirectSend(keyAtSend, quoteKeyAtSend, text);
        clearSentAttachments(attachmentIdsAtSend);
        if (isCurrentScope) {
          setNotice(directStatusCopy(status, action, botName, response.message.reason).detail);
          onSent?.(text);
          onRefreshBots?.();
        }
        return;
      }
      // The bot did not take the message: keep newer text; a quoted send restores typed text and keeps the quote for retry.
      restoreFailedDirectDraft(keyAtSend, text, typedAtSend);
      addDirectFailure(failureStoreKey, {
        key: clientMessageId,
        clientMessageId,
        text,
        action,
        status: status === "declined" ? "declined" : "uncertain",
        reason: response.message.reason ?? null,
        reasonCode: directReasonCodeOf(response.message),
        retry: status === "declined" ? "same-id" : "new-id",
        ...(typedAtSend === text ? {} : { typed: typedAtSend }),
        ...(attachmentIdsAtSend.length > 0 ? { attachmentIds: attachmentIdsAtSend, attachments: attachmentMetasAtSend } : {}),
      });
      if (isCurrentScope) onRefreshBots?.();
    } catch (failure) {
      const api = failure instanceof ApiFailure ? failure : null;
      const message = api ? api.message : "Couldn't reach the Orbyn service.";
      // W2's pre-enqueue attachment refusals are definitive: declined with the server reason, never "uncertain".
      const refused = api !== null && DIRECT_ATTACHMENT_REFUSAL_CODES.includes(api.code);
      restoreFailedDirectDraft(keyAtSend, text, typedAtSend);
      addDirectFailure(failureStoreKey, {
        key: clientMessageId,
        clientMessageId,
        text,
        action,
        status: refused ? "declined" : "uncertain",
        reason: refused ? message : message + " Retrying uses the same message id, so a received message is not sent again.",
        retry: "same-id",
        ...(typedAtSend === text ? {} : { typed: typedAtSend }),
        ...(attachmentIdsAtSend.length > 0 ? { attachmentIds: attachmentIdsAtSend, attachments: attachmentMetasAtSend } : {}),
      });
    } finally {
      if (scopeGenRef.current === sendScope) {
        sendingRef.current = false;
        setSending(false);
        deliveries.refresh();
      }
    }
  }, [botId, botName, clearSentAttachments, deliveries, draftKey, failureStoreKey, onRefreshBots, onSent, projectId, quoteKey, threadId]);

  const submit = useCallback((action: DirectBotAction | "chief") => {
    if (action === "chief") { askChief(); return; }
    const typed = draft.trim();
    const text = directPromptWithQuote(typed, quote);
    const attachmentIds = attach.ids;
    if (action === "steer" && hasAttachments) return;
    if (!text.trim() || sending || sendingRef.current || offline || model.primary === null || attach.uploading || attach.blockReason) return;
    // Reuse a durable id when this exact prompt, action and attachment set was declined or left unanswered.
    const existing = failures.find((entry) => entry.text === text && entry.action === action && entry.retry === "same-id"
      && sameAttachmentIds(entry.attachmentIds ?? [], attachmentIds));
    void runSend(text, action, existing?.clientMessageId ?? newClientMessageId(), existing?.key, typed, attachmentIds, attach.ready);
  }, [askChief, attach.blockReason, attach.ids, attach.ready, attach.uploading, draft, failures, hasAttachments, model.primary, offline, quote, runSend, sending]);

  const retry = useCallback((failure: DirectFailure) => {
    if (chief || model.readOnly || sending || sendingRef.current || offline) return;
    const id = failure.retry === "same-id" ? failure.clientMessageId : newClientMessageId();
    void runSend(failure.text, failure.action, id, failure.key, failure.typed ?? failure.text, failure.attachmentIds ?? [], failure.attachments ?? []);
  }, [chief, model.readOnly, offline, runSend, sending]);

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    event.preventDefault();
    if (recipient === "chief") {
      if (!sending && !offline) askChief();
      return;
    }
    if (canSubmit && model.primary) submit(model.primary);
  };

  // Newest four rows, plus any older queued rows so a waiting message's Edit/Remove stays reachable.
  const serverMessages = effectiveMessages.filter((message) => !failures.some((entry) => entry.clientMessageId === message.client_message_id));
  const recentRows = serverMessages.slice(-4).reverse();
  const olderQueued = serverMessages
    .slice(0, Math.max(0, serverMessages.length - 4))
    .filter((message) => message.status === "queued")
    .reverse()
    .filter((message) => !recentRows.some((row) => row.id === message.id));
  const serverRows = [...recentRows, ...olderQueued];

  const beginEdit = useCallback((message: DirectBotMessage) => {
    if (queueBusy || offline || !isEditableQueuedMessage(message)) return;
    const saved = currentEdit(directKey, message.id);
    setEditTarget({ id: message.id, draftKey: directKey, text: saved?.text || message.queued_text || "", saved });
    setQueueError(null);
  }, [directKey, offline, queueBusy]);

  const changeEditText = useCallback((message: DirectBotMessage, text: string) => {
    const saved = writeEdit(directKey, message.id, text);
    if (text && !saved) {
      setQueueError("Edit not applied. Use up to 100,000 characters without unsupported control characters.");
      return;
    }
    setEditTarget({ id: message.id, draftKey: directKey, text, saved });
    setQueueError(null);
  }, [directKey]);

  const cancelEdit = useCallback((messageId: string) => {
    settleEdit(editTarget?.saved);
    setEditTarget((current) => (current?.id === messageId ? null : current));
    setQueueError(null);
  }, [editTarget]);

  const saveEdit = useCallback(async (message: DirectBotMessage) => {
    if (queueBusy || offline || editTarget?.id !== message.id || editTarget.draftKey !== directKey) return;
    const text = editText.trim();
    if (!text) {
      setQueueError("Enter a message before saving the edit.");
      return;
    }
    const submitted = editTarget.saved;
    setQueueBusy({ op: "edit", id: message.id });
    setQueueError(null);
    try {
      const response = await editDirectBotMessage(threadId, botId, message.id, { text });
      setQueueOverrides((previous) => ({ ...previous, [message.id]: response.message }));
      settleEdit(submitted);
      setEditTarget((current) => (current === editTarget ? null : current));
      deliveries.refresh();
      onRefreshBots?.();
    } catch (failure) {
      const api = failure instanceof ApiFailure ? failure : null;
      const detail = api ? api.message : "Couldn't reach the Orbyn service.";
      setQueueError("Couldn't save the edit · " + detail);
      deliveries.refresh();
      const noLongerEditable = api?.code === "task_busy" || api?.code === "not_found";
      if (noLongerEditable) {
        setEditTarget((current) => (current === editTarget ? null : current));
        if (settleEdit(submitted, true)) setNotice(RESTORED_EDIT);
      }
    } finally {
      setQueueBusy(null);
    }
  }, [botId, deliveries, directKey, editText, offline, onRefreshBots, queueBusy, editTarget, threadId]);

  const removeQueued = useCallback(async (message: DirectBotMessage) => {
    if (queueBusy || offline) return;
    const text = message.queued_text ?? "";
    setQueueBusy({ op: "remove", id: message.id });
    setQueueError(null);
    try {
      const response = await removeDirectBotMessage(threadId, botId, message.id);
      if (text && message.client_message_id) {
        // Removal records declined with a readable reason and stores no prompt. Keep the prompt as a
        // local declined entry so it can be retried with the same durable client id (also across reloads).
        const removedAttachments = directMessageAttachments(message);
        addDirectFailure(failureStoreKey, {
          key: message.client_message_id,
          clientMessageId: message.client_message_id,
          text,
          action: message.action,
          status: "declined",
          reason: response.message.reason?.trim() || REMOVED_BEFORE_START_REASON,
          retry: "same-id",
          ...(removedAttachments.length > 0 ? { attachments: removedAttachments, attachmentIds: attachmentIdsOf(removedAttachments) } : {}),
        });
      } else {
        setQueueOverrides((previous) => ({ ...previous, [message.id]: response.message }));
      }
      setEditTarget((current) => (current?.id === message.id ? null : current));
      deliveries.refresh();
      onRefreshBots?.();
    } catch (failure) {
      const api = failure instanceof ApiFailure ? failure : null;
      const detail = api ? api.message : "Couldn't reach the Orbyn service.";
      setQueueError("Couldn't remove the queued message · " + detail);
      // A refusal never marks the row removed locally; refresh so it shows the service's real state.
      deliveries.refresh();
    } finally {
      setQueueBusy(null);
    }
  }, [botId, deliveries, failureStoreKey, offline, onRefreshBots, queueBusy, threadId]);

  return (
    <div className="crew-direct-composer" role="group" aria-label={chief ? ariaLabel : "Direct message to " + botName}>
      <DirectRecipientSwitch recipient={recipient} botName={botName} readOnly={directReadOnly} onSelect={setRecipient} />
      {queueEdits.map((edit) => {
        const row = effectiveMessages.find((message) => message.id === edit.id);
        if (!edit.locked && !directReadOnly && (deliveries.status !== "ready" ||
          (row && isEditableQueuedMessage(row)) || queueBusy?.id === edit.id)) return null;
        return (
          <details key={edit.version} className="crew-direct-notice">
            <summary>Message locked. View your unsent edit.</summary>
            <textarea className="crew-delivery-edit-input" aria-label="Unsent bot edit" readOnly value={edit.text} />
            <button className="crew-direct-link" type="button" onClick={() => settleEdit(edit)}>Dismiss edit</button>
          </details>
        );
      })}
      {directReadOnly ? (
        <div className="crew-direct-readonly" role="note">
          <p>{model.statusLine}</p>
          {draft && (
            <details className="crew-direct-notice">
              <summary>View unsent bot draft</summary>
              <pre className="crew-direct-recovered" aria-label="Unsent bot draft" tabIndex={0}>{draft}</pre>
            </details>
          )}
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
                const copy = directStatusCopy(failure.status === "declined" ? "declined" : "uncertain", failure.action, botName, failure.reason, failure.reasonCode);
                return (
                  <div key={failure.key} role="listitem" className="crew-delivery-row" data-status={failure.status} data-direct-failure={directFailureKind(failure.status, failure.reason, failure.reasonCode) ?? undefined}>
                    <span className={"crew-direct-pill " + copy.tone}>{copy.label}</span>
                    <span className="crew-delivery-text">
                      {directActionLabel(failure.action)} · {failure.text}
                    </span>
                    {failure.attachments && failure.attachments.length > 0 ? (
                      <DirectMessageAttachments attachments={failure.attachments} label="Attachments on the failed message" />
                    ) : null}
                    <small>{copy.detail}</small>
                    {chief ? <small>{model.readOnly ? model.statusLine : `Switch to ${botName} to retry.`}</small> : (
                      <button type="button" className="crew-direct-link" disabled={sending || offline} onClick={() => retry(failure)}>
                        {failure.retry === "same-id" ? "Retry" : "Send again"}
                      </button>
                    )}
                  </div>
                );
              })}
              {serverRows.map((message) => {
                const reasonCode = directReasonCodeOf(message);
                const copy = directStatusCopy(message.status, message.action, botName, message.reason, reasonCode);
                const editable = isEditableQueuedMessage(message);
                const editing = editable && editTarget?.draftKey === directKey && editTarget.id === message.id;
                const busyRemove = queueBusy?.op === "remove" && queueBusy.id === message.id;
                const busyEdit = queueBusy?.op === "edit" && queueBusy.id === message.id;
                const excerpt = (message.queued_text ?? "").slice(0, 48);
                const rowAttachments = directMessageAttachments(message);
                return (
                  <div key={message.id} role="listitem" className="crew-delivery-row" data-status={message.status} data-direct-failure={directFailureKind(message.status, message.reason, reasonCode) ?? undefined}>
                    <span className={"crew-direct-pill " + copy.tone}>{copy.label}</span>
                    {editing ? (
                      <div className="crew-delivery-edit">
                        <textarea
                          className="crew-delivery-edit-input"
                          aria-label={"Edit queued message to " + botName}
                          rows={2}
                          value={editText}
                          disabled={busyEdit || offline}
                          onChange={(event) => changeEditText(message, event.target.value)}
                        />
                        <div className="crew-delivery-edit-actions">
                          <button
                            type="button"
                            className="crew-direct-link"
                            disabled={busyEdit || offline || editText.trim().length === 0}
                            onClick={() => { void saveEdit(message); }}
                          >
                            {busyEdit ? "Saving…" : "Save"}
                          </button>
                          <button type="button" className="crew-direct-link" disabled={busyEdit} onClick={() => cancelEdit(message.id)}>
                            Cancel
                          </button>
                        </div>
                        <DirectMessageAttachments attachments={rowAttachments} label="Attachments on this queued message" />
                      </div>
                    ) : (
                      <>
                        {editable ? (
                          <>
                            <span className="crew-delivery-text">{message.queued_text}</span>
                            <span className="crew-delivery-actions">
                              <button
                                type="button"
                                className="crew-direct-link"
                                aria-label={"Edit queued message: " + excerpt}
                                disabled={Boolean(queueBusy) || offline}
                                onClick={() => beginEdit(message)}
                              >
                                Edit
                              </button>
                              <button
                                type="button"
                                className="crew-direct-link"
                                aria-label={"Remove queued message: " + excerpt}
                                disabled={Boolean(queueBusy) || offline}
                                onClick={() => { void removeQueued(message); }}
                              >
                                {busyRemove ? "Removing…" : "Remove"}
                              </button>
                            </span>
                            <DirectMessageAttachments attachments={rowAttachments} label="Attachments on the queued message" />
                            <small>Queued · not sent · editable</small>
                          </>
                        ) : (
                          <>
                            <span className="crew-delivery-text">
                              {directActionLabel(message.action)}{message.status === "declined" && message.reason ? " · " + message.reason : ""}
                            </span>
                            <DirectMessageAttachments attachments={rowAttachments} label="Attachments on this message" />
                            <small>{copy.detail}</small>
                          </>
                        )}
                      </>
                    )}
                  </div>
                );
              })}
            </div>
          ) : null}
          {queueError ? <p className="crew-direct-error" role="alert">{queueError}</p> : null}
          {notice ? <p className="crew-direct-notice" role="status" aria-live="polite">{notice}</p> : null}
          {offlineCopy ? <p className="crew-direct-offline" role="status">{offlineCopy}</p> : null}
          <div className="composer-box crew-direct-box">
            {quote ? <DirectQuoteChip quote={quote} onRemove={() => setQuote(null)} /> : null}
            <DirectAttachmentArea state={attach} recipient={recipient} actionAlert={steerBlocked ? DIRECT_ATTACHMENT_STEER_COPY : null} />
            <textarea
              ref={fieldRef}
              aria-label={ariaLabel}
              rows={2}
              placeholder={placeholder}
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={onKeyDown}
              disabled={offline}
            />
            <div className="tools">
              {recipient === "direct" ? (
                <AttachFilesButton
                  filePicker={attach.filePicker}
                  onPick={attach.pick}
                  disabled={attach.pickerDisabled}
                  disabledReason={attach.pickerDisabledReason}
                />
              ) : null}
              {!chief && <span className="crew-direct-hint">{model.statusLine}</span>}
              <span className="grow" />
              {!chief && model.canStop && onStop ? (
                <button type="button" className="crew-direct-stop" disabled={offline} onClick={() => onStop(botId)}>
                  Stop {botName}
                </button>
              ) : null}
              {!chief && model.secondary && model.secondaryLabel ? (
                <Button
                  small
                  tone="secondary"
                  disabled={(!trimmed && !quote) || sending || offline || !attachmentsReady}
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
          {!chief && !steerBlocked && <div className="crew-direct-foot">{model.enterHint}</div>}
          {!chief && hasAttachments && (
            <p className="crew-direct-note">Files stay with this draft when you switch recipients.</p>
          )}
        </>
      )}
    </div>
  );
}
