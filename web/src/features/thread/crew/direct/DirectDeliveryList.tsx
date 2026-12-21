/** Delivery and failure status list for the direct bot composer, including inline queued-message editing. */
import type { DirectBotMessage } from "../../../../generated/DirectBotMessage";
import { directMessageAttachments } from "./attachments/directAttachmentContract";
import { DirectMessageAttachments } from "./attachments/DirectMessageAttachments";
import {
  directActionLabel,
  directFailureKind,
  directReasonCodeOf,
  directStatusCopy,
  isEditableQueuedMessage,
} from "./directModel";
import type { DirectFailure } from "./directStore";

export interface DirectDeliveryListProps {
  botName: string;
  chief: boolean;
  readOnly: boolean;
  statusLine: string;
  sending: boolean;
  offline: boolean;
  failures: readonly DirectFailure[];
  serverRows: readonly DirectBotMessage[];
  editingMessageId: string | null;
  editText: string;
  queueBusy: { op: "edit" | "remove"; id: string } | null;
  onRetry: (failure: DirectFailure) => void;
  onBeginEdit: (message: DirectBotMessage) => void;
  onChangeEditText: (message: DirectBotMessage, text: string) => void;
  onSaveEdit: (message: DirectBotMessage) => Promise<void>;
  onCancelEdit: (messageId: string) => void;
  onRemoveQueued: (message: DirectBotMessage) => Promise<void>;
}

export function DirectDeliveryList({
  botName,
  chief,
  readOnly,
  statusLine,
  sending,
  offline,
  failures,
  serverRows,
  editingMessageId,
  editText,
  queueBusy,
  onRetry,
  onBeginEdit,
  onChangeEditText,
  onSaveEdit,
  onCancelEdit,
  onRemoveQueued,
}: DirectDeliveryListProps) {
  if (failures.length === 0 && serverRows.length === 0) return null;

  return (
    <div className="crew-delivery" role="list" aria-label="Delivery status" aria-live="polite">
      {failures.map((failure) => {
        const copy = directStatusCopy(
          failure.status === "declined" ? "declined" : "uncertain",
          failure.action,
          botName,
          failure.reason,
          failure.reasonCode,
        );
        return (
          <div
            key={failure.key}
            role="listitem"
            className="crew-delivery-row"
            data-status={failure.status}
            data-direct-failure={directFailureKind(failure.status, failure.reason, failure.reasonCode) ?? undefined}
          >
            <span className={"crew-direct-pill " + copy.tone}>{copy.label}</span>
            <span className="crew-delivery-text">
              {directActionLabel(failure.action)} · {failure.text}
            </span>
            {failure.attachments && failure.attachments.length > 0 ? (
              <DirectMessageAttachments attachments={failure.attachments} label="Attachments on the failed message" />
            ) : null}
            <small>{copy.detail}</small>
            {chief ? <small>{readOnly ? statusLine : `Switch to ${botName} to retry.`}</small> : (
              <button type="button" className="crew-direct-link" disabled={sending || offline} onClick={() => onRetry(failure)}>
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
        const editing = editable && editingMessageId === message.id;
        const busyRemove = queueBusy?.op === "remove" && queueBusy.id === message.id;
        const busyEdit = queueBusy?.op === "edit" && queueBusy.id === message.id;
        const excerpt = (message.queued_text ?? "").slice(0, 48);
        const rowAttachments = directMessageAttachments(message);
        return (
          <div
            key={message.id}
            role="listitem"
            className="crew-delivery-row"
            data-status={message.status}
            data-direct-failure={directFailureKind(message.status, message.reason, reasonCode) ?? undefined}
          >
            <span className={"crew-direct-pill " + copy.tone}>{copy.label}</span>
            {editing ? (
              <div className="crew-delivery-edit">
                <textarea
                  className="crew-delivery-edit-input"
                  aria-label={"Edit queued message to " + botName}
                  rows={2}
                  value={editText}
                  disabled={busyEdit || offline}
                  onChange={(event) => onChangeEditText(message, event.target.value)}
                />
                <div className="crew-delivery-edit-actions">
                  <button
                    type="button"
                    className="crew-direct-link"
                    disabled={busyEdit || offline || editText.trim().length === 0}
                    onClick={() => { void onSaveEdit(message); }}
                  >
                    {busyEdit ? "Saving…" : "Save"}
                  </button>
                  <button type="button" className="crew-direct-link" disabled={busyEdit} onClick={() => onCancelEdit(message.id)}>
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
                        onClick={() => onBeginEdit(message)}
                      >
                        Edit
                      </button>
                      <button
                        type="button"
                        className="crew-direct-link"
                        aria-label={"Remove queued message: " + excerpt}
                        disabled={Boolean(queueBusy) || offline}
                        onClick={() => { void onRemoveQueued(message); }}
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
  );
}
