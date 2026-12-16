/** Direct-draft attachment chips, picker note and honest refusal/upload state, above the composer field. */
import { AttachmentStrip } from "../../../composer/attachments/AttachmentStrip";
import type { DirectRecipient } from "../directModel";
import type { DirectAttachmentsState } from "./useDirectAttachments";

export function DirectAttachmentArea({ state, recipient }: { state: DirectAttachmentsState; recipient: DirectRecipient }) {
  if (recipient !== "direct") return null;
  return (
    <>
      {state.pickerNote && state.pickerNote !== state.alert ? (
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
      {state.alert ? (
        <p
          className={state.alertRole === "alert" ? "crew-direct-error crew-direct-attachment-alert" : "crew-direct-notice crew-direct-attachment-alert"}
          role={state.alertRole}
        >
          {state.alert}
        </p>
      ) : null}
    </>
  );
}
