import type { Dispatch, ReactNode, RefObject, SetStateAction } from "react";
import type { Thread } from "../../../../api/types";
import { MAX_PROMPT_CHARS, charactersOver, promptWithChips, type ComposerChip } from "../../../../product/composer/composerContext";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import { SnapshotCapturingChip } from "../../../snapshot";
import { ComposerChipShelf, copyChips } from "../ComposerChips";
import { AttachmentStrip, type ShownAttachment } from "../attachments/AttachmentStrip";
import { CodeBar } from "../input/CodeBar";
import type { OpenFence } from "../input/composerCodeBlock";

export function ComposerBoxShelf({
  thread,
  draft,
  chips,
  layer,
  fence,
  snapshotCapturing,
  attachments,
  overBy,
  pendingNotice,
  voiceShelf,
  fieldRef,
  onSetDraft,
  onCancelSnapshot,
  setAttachments,
  startUpload,
  cancelUpload,
  onRemoveSnapshotText,
}: {
  thread: Thread;
  draft: string;
  chips: readonly ComposerChip[];
  layer: ReactNode;
  fence: OpenFence | null;
  snapshotCapturing: boolean;
  attachments: ShownAttachment[];
  overBy: number;
  pendingNotice?: string | null;
  voiceShelf?: ReactNode;
  fieldRef?: RefObject<HTMLTextAreaElement | null>;
  onSetDraft: (threadId: string, draft: string) => void;
  onCancelSnapshot: () => void;
  setAttachments: Dispatch<SetStateAction<ShownAttachment[]>>;
  startUpload: (entry: ShownAttachment) => void;
  cancelUpload: (entry: ShownAttachment) => void;
  onRemoveSnapshotText: (entry: ShownAttachment) => void;
}) {
  const removeChip = useComposerChips((state) => state.remove);

  return (
    <>
      <ComposerChipShelf
        threadId={thread.id}
        chips={chips}
        onUpdate={(chip) => {
          const state = useComposerChips.getState();
          const next = (state.chips[thread.id] ?? []).map((current) => (current.id === chip.id ? chip : current));
          if (charactersOver(promptWithChips(useUi.getState().drafts[thread.id] ?? "", next))) return false;
          state.update(thread.id, chip);
          return true;
        }}
        onRemove={(id) => removeChip(thread.id, id)}
        onEmptyFocus={() => fieldRef?.current?.focus()}
        onCopy={(copy) =>
          void copyChips(copy).then((ok) =>
            useUi.getState().pushToast(ok ? "Chip copied" : "Couldn't copy the chip"),
          )
        }
      />
      {layer}
      {fence ? <CodeBar thread={thread} draft={draft} fence={fence} setDraft={onSetDraft} /> : null}
      {snapshotCapturing ? <SnapshotCapturingChip onCancel={onCancelSnapshot} /> : null}
      {attachments.length > 0 ? (
        <AttachmentStrip
          attachments={attachments}
          setAttachments={setAttachments}
          startUpload={startUpload}
          cancel={cancelUpload}
          onRemoveSnapshotText={onRemoveSnapshotText}
        />
      ) : null}
      {pendingNotice ? (
        <p className="composer-decline-notice" role="status" data-composer-pending-notice="">
          {pendingNotice}
        </p>
      ) : null}
      {overBy > 0 ? (
        <p className="composer-over" role="alert">
          {overBy.toLocaleString()} characters over the {MAX_PROMPT_CHARS.toLocaleString()} limit. Your message stays here.
        </p>
      ) : null}
      {voiceShelf}
    </>
  );
}
