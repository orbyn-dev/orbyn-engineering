import { X } from "lucide-react";
import type { FileContent } from "../../../api/types";
import { navigate } from "../../../product/state/route";
import { Dialog } from "../../../ui/Dialog";
import { Button, IconButton } from "../../../ui/controls";
import { useIdeMode } from "../ideModeStore";
import { nameOf, type CodeSession, type Document } from "../session/codeSession";
import { disambiguateTabLabels } from "./tabUtils";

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
  const showConflict = Boolean(conflict && current && !diffActive);
  const showDeleted = Boolean(deletedOnDisk && current && !diffActive);
  if (!browserReadOnly && !agentLocked && !error && !recoveryLimited && !loading && !showConflict && !showDeleted) {
    return null;
  }
  return (
    <div className="code-banners">
      {browserReadOnly && (
        <div className="code-banner" data-tone="info" role="status">
          <span>Viewing in browser — editing, Git staging, and terminals require the Orbyn desktop app.</span>
        </div>
      )}
      {agentLocked && (
        <div className="code-banner" data-tone="warn" role="status">
          <span>Read-only while <strong>{blockerThreadTitle || "Active chat"}</strong> is active on this checkout.</span>
          {blockerThreadId && (
            <span className="code-banner-actions">
              <Button small onClick={() => { navigate({ name: "thread", id: blockerThreadId }); void useIdeMode.getState().setMode("ade"); }}>
                View chat
              </Button>
            </span>
          )}
        </div>
      )}
      {error && (
        <div className="code-banner" role="alert">
          <span>{error}</span>
          <IconButton label="Dismiss error" onClick={() => session.store.setState({ error: "" })}><X size={14} /></IconButton>
        </div>
      )}
      {recoveryLimited && <div className="code-banner" role="status"><span>Some edits only live in this window. Save before reloading.</span></div>}
      {loading && <div className="code-banner" role="status"><span>Opening {loading}…</span></div>}
      {showConflict && current && (
        <div className="code-banner" role="alert">
          <span>{nameOf(current.file.path)} changed on disk</span>
          <span className="code-banner-actions">
            <Button small onClick={onCompare}>Compare files</Button>
          </span>
        </div>
      )}
      {showDeleted && current && (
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
    </div>
  );
}

export interface WorkbenchDialogsProps {
  session: CodeSession;
  closeDoc: Document | undefined;
  locked: boolean;
  fallbackFocus?: () => HTMLElement | null;
  onDismissClose(): void;
  onSaveBeforeClose(doc: Document): Promise<void>;
}

export function WorkbenchDialogs({
  session,
  closeDoc,
  locked,
  fallbackFocus,
  onDismissClose,
  onSaveBeforeClose,
}: WorkbenchDialogsProps) {
  if (!closeDoc) return null;
  const label = disambiguateTabLabels(session.store.getState().docs.map((doc) => doc.file.path)).get(closeDoc.file.path);
  const displayName = label?.dir ? `${label.dir}/${label.name}` : nameOf(closeDoc.file.path);
  return (
    <Dialog
      title={"Save " + displayName + " before closing?"}
      onClose={onDismissClose}
      busy={closeDoc.saving}
      fallbackFocus={fallbackFocus}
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
  );
}
