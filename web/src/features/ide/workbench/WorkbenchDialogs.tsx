import { X } from "lucide-react";
import type { FileContent } from "../../../api/types";
import { navigate } from "../../../product/state/route";
import { Dialog } from "../../../ui/Dialog";
import { Button, IconButton } from "../../../ui/controls";
import { useIdeMode } from "../ideModeStore";
import { nameOf, type CodeSession, type Document } from "../session/codeSession";

export interface WorkbenchBannersProps {
  session: CodeSession;
  browserReadOnly: boolean;
  agentLocked: boolean;
  blockerThreadId?: string;
  blockerThreadTitle?: string;
  error: string;
  recoveryLimited: boolean;
  loading: string;
  current: Document | undefined;
  diffActive: boolean;
  conflict: FileContent | undefined;
  deletedOnDisk: boolean;
  locked: boolean;
  onCompare(): void;
}

export function WorkbenchBanners({
  session,
  browserReadOnly,
  agentLocked,
  blockerThreadId,
  blockerThreadTitle,
  error,
  recoveryLimited,
  loading,
  current,
  diffActive,
  conflict,
  deletedOnDisk,
  locked,
  onCompare,
}: WorkbenchBannersProps) {
  return (
    <>
      {browserReadOnly && (
        <div className="code-banner" data-tone="info" role="status">
          <span>Viewing in browser — editing, Git staging, and terminals require the Orbyn desktop app.</span>
        </div>
      )}
      {agentLocked && (
        <div className="code-banner" data-tone="warn" role="status">
          <span>Read-only while <strong>{blockerThreadTitle || "Active thread"}</strong> is active on this checkout.</span>
          {blockerThreadId && (
            <span className="code-banner-actions">
              <Button small onClick={() => { navigate({ name: "thread", id: blockerThreadId }); void useIdeMode.getState().setMode("ade"); }}>
                View thread
              </Button>
            </span>
          )}
        </div>
      )}
      {error && (
        <div className="code-banner" role="alert">
          {error}
          <IconButton label="Dismiss error" onClick={() => session.store.setState({ error: "" })}><X size={14} /></IconButton>
        </div>
      )}
      {recoveryLimited && <div className="code-banner" role="status">Some edits only live in this window. Save before reloading.</div>}
      {loading && <div className="code-banner" role="status">Opening {loading}…</div>}
      {conflict && current && !diffActive && (
        <div className="code-banner" role="alert">
          <span>{nameOf(current.file.path)} changed on disk</span>
          <span className="code-banner-actions">
            <Button small onClick={onCompare}>Compare files</Button>
          </span>
        </div>
      )}
      {deletedOnDisk && current && !diffActive && (
        <div className="code-banner" data-tone="error" role="alert">
          <span>{nameOf(current.file.path)} was deleted on disk.</span>
          <span className="code-banner-actions">
            <Button small tone="primary" busy={current.saving} disabled={locked || current.file.read_only}
              onClick={() => void session.save(current.file.path, null)}>Save as new file</Button>
            <Button small tone="danger" disabled={current.saving}
              onClick={() => session.close(current.file.path, false)}>Discard &amp; close</Button>
          </span>
        </div>
      )}
    </>
  );
}

export interface WorkbenchDialogsProps {
  session: CodeSession;
  closeDoc: Document | undefined;
  comparing: boolean;
  conflict: FileContent | undefined;
  current: Document | undefined;
  locked: boolean;
  onDismissClose(): void;
  onSaveBeforeClose(doc: Document): Promise<void>;
  onDismissCompare(): void;
}

export function WorkbenchDialogs({
  session,
  closeDoc,
  comparing,
  conflict,
  current,
  locked,
  onDismissClose,
  onSaveBeforeClose,
  onDismissCompare,
}: WorkbenchDialogsProps) {
  return (
    <>
      {closeDoc && (
        <Dialog
          title={"Save " + nameOf(closeDoc.file.path) + " before closing?"}
          onClose={onDismissClose}
          busy={closeDoc.saving}
          footer={(
            <>
              <Button disabled={closeDoc.saving} onClick={onDismissClose}>Cancel</Button>
              <Button disabled={closeDoc.saving} tone="danger" onClick={() => {
                session.close(closeDoc.file.path, closeDoc.conflictKind !== "deleted_on_disk");
                onDismissClose();
              }}>Discard</Button>
              <Button tone="primary" busy={closeDoc.saving} disabled={locked || closeDoc.file.read_only}
                onClick={() => void onSaveBeforeClose(closeDoc)}>Save</Button>
            </>
          )}
        >
          <p>{closeDoc.conflict
            ? "This file changed on disk. Choose Save to compare and resolve the conflict before closing, or Discard to remove your unsaved edits."
            : closeDoc.conflictKind === "deleted_on_disk"
              ? "This file was deleted on disk. Choose Save to recreate it with your edits, or Discard to close without saving."
              : "Discarding removes your unsaved edits from this window."}</p>
        </Dialog>
      )}
      {comparing && conflict && current && (
        <Dialog
          title={"Compare " + current.file.path}
          className="code-compare"
          busy={current.saving}
          onClose={onDismissCompare}
          footer={(
            <>
              <Button disabled={current.saving} onClick={onDismissCompare}>Cancel</Button>
              <Button disabled={current.saving} onClick={() => {
                session.update(current.file.path, { text: conflict.content, file: conflict, conflict: undefined, conflictKind: undefined, recoveryBase: undefined });
                onDismissCompare();
              }}>Reload from disk</Button>
              <Button tone="primary" busy={current.saving} disabled={locked || conflict.read_only || conflict.binary} onClick={async () => {
                await session.save(current.file.path, conflict.revision);
                onDismissCompare();
              }}>Save my version</Button>
            </>
          )}
        >
          <div className="code-comparison">
            <div><h3>On disk</h3><pre>{conflict.content}</pre></div>
            <div><h3>My version</h3><pre>{current.text}</pre></div>
          </div>
        </Dialog>
      )}
    </>
  );
}
