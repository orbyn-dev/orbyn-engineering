import type { Dispatch, RefObject, SetStateAction } from "react";
import type { Thread } from "../../../../api/types";
import { useSnapshotDraftFlow, withoutAccessibleText } from "../../../snapshot";
import type { ShownAttachment } from "./AttachmentStrip";

/** Keep captures and their editable source only in this window until Send. */
export function useComposerSnapshot(
  thread: Thread,
  setAttachments: Dispatch<SetStateAction<ShownAttachment[]>>,
  field?: RefObject<HTMLTextAreaElement | null>,
) {
  const flow = useSnapshotDraftFlow({
    kind: "thread",
    threadId: thread.id,
    label: thread.title ?? "this thread",
    menu: true,
    focus: () => field?.current?.focus(),
    receive: async (draft) => {
      setAttachments((current) => [...current, {
        key: draft.captureId,
        file: draft.file,
        name: draft.name,
        preview: draft.preview,
        id: null,
        failure: null,
        snapshot: { source: draft.source, captureId: draft.captureId },
      }]);
    },
  });
  const removeText = (entry: ShownAttachment) => {
    if (!entry.snapshot) return;
    const source = withoutAccessibleText(entry.snapshot.source);
    setAttachments((current) => current.map((file) => file.key === entry.key
      ? { ...file, snapshot: { ...file.snapshot!, source } }
      : file));
  };
  return { flow, removeText };
}
