/** Direct-draft attachment chips, picker note and honest refusal/upload state, above the composer field. */
import { AttachmentStrip } from "../../../composer/attachments/AttachmentStrip";
import type { DirectRecipient } from "../directModel";
import type { DirectAttachmentsState } from "./useDirectAttachments";

export function DirectAttachmentArea({ state, recipient, actionAlert }: {
  state: DirectAttachmentsState;
  recipient: DirectRecipient;
  /** An action-level refusal (e.g. W2's text-only steer) shown while it applies. */
  actionAlert?: string | null;
}) {
  if (recipient !== "direct") return null;
  const alert = state.alert ?? actionAlert ?? null;
  const alertRole = state.alert ? state.alertRole : "alert";
  return (
    <>
      {state.pickerNote && state.pickerNote !== alert ? (
        <p className="crew-direct-attachment-note" role="status">
          {state.pickerNote}
        </p>
      ) : null}
      {state.attachments.length > 0 ? (
        <AttachmentStrip
          attachments={state.attachments}
          setAttachments={state.setAttachments}
          startUpload={state.startUpload}
          cancel={state.cancel}
          showMeta
        />
      ) : null}
      {alert ? (
        <p
          className={alertRole === "alert" ? "crew-direct-error crew-direct-attachment-alert" : "crew-direct-notice crew-direct-attachment-alert"}
          role={alertRole}
        >
          {alert}
        </p>
      ) : null}
    </>
  );
}
