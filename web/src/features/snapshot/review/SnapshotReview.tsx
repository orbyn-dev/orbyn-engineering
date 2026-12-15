import { useState } from "react";
import { Dialog } from "../../../ui/Dialog";
import { NativeButton } from "../../../ui/native";
import { useSnapshot } from "../runtime";
import { ACCESSIBILITY_TEXT_WARNING } from "../types";

/** The object URL stays local until the original composer receives explicit approval. */
export function SnapshotReview() {
  const review = useSnapshot(state => state.review);
  const [removed, setRemoved] = useState<string | null>(null);
  if (!review) return null;
  const { draft, target } = review;
  const { captureId, source } = draft;
  const discard = () => void useSnapshot.getState().discard(captureId);
  const attach = () => void useSnapshot.getState().attach(captureId, removed === captureId);
  return (
    <Dialog title="Review capture" onClose={discard} footer={<>
      <NativeButton onClick={discard}>Discard</NativeButton>
      <NativeButton variant="primary" onClick={attach}>Attach to draft</NativeButton>
    </>}>
      <div className="snapshot-review">
        <p><b>{source.app_name}</b> · {source.window_title}</p>
        <img src={draft.preview} alt={`Captured window from ${source.app_name}`} />
        <p>Attach to <b>{target.kind === "draft" ? "New chat" : target.label}</b>. Nothing is sent to the agent until you send your message.</p>
        {source.accessible_text && removed !== captureId ? (
          <div className="snapshot-accessibility">
            <div className="snapshot-accessibility-head">
              <b>Accessibility text</b>
              <NativeButton size="sm" onClick={() => setRemoved(captureId)}>Remove text</NativeButton>
            </div>
            <pre tabIndex={0}>{source.accessible_text}</pre>
            <small>{ACCESSIBILITY_TEXT_WARNING}</small>
          </div>
        ) : null}
      </div>
    </Dialog>
  );
}
