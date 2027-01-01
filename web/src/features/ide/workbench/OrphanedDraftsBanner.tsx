import { useEffect, useRef, useState } from "react";
import { useWorkspace } from "../../../product/state/workspace";
import { Dialog } from "../../../ui/Dialog";
import { Button } from "../../../ui/controls";
import {
  clearOrphanedDrafts, copyDraftText, discardOrphanedDraft, downloadDraftText,
  formatOrphanedDraftsText, resolveOrphanedProjectName, useOrphanedDrafts,
} from "../session/orphanedDrafts";

export function OrphanedDraftsBanner() {
  const drafts = useOrphanedDrafts(s => s.drafts);
  const projects = useWorkspace(s => s.projects.data);
  const [open, setOpen] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const reviewRef = useRef<HTMLButtonElement>(null);

  useEffect(() => { if (drafts.length === 0) setOpen(false); }, [drafts.length]);
  if (drafts.length === 0) return null;

  const copy = async (text: string, ok: string) => {
    setNotice(""); setError("");
    if (await copyDraftText(text)) setNotice(ok); else setError("Couldn’t copy drafts. Copy the text from each file below.");
  };
  const downloadAll = () => {
    setNotice(""); setError("");
    if (downloadDraftText(formatOrphanedDraftsText(drafts, projects), "orbyn-recovered-drafts.txt")) setNotice("Drafts downloaded.");
    else setError("Couldn’t download drafts. Copy the text from each file below.");
  };

  return <>
    <div className="code-banner" role="region" aria-label="Recovered unsaved edits" data-tone="warn">
      <span>{drafts.length === 1 ? "1 unsaved edit was kept from a removed project or checkout." : `${drafts.length} unsaved edits were kept from a removed project or checkout.`}</span>
      <span className="code-banner-actions">
        <Button ref={reviewRef} small onClick={() => { setNotice(""); setError(""); setOpen(true); }}>Review drafts</Button>
      </span>
    </div>
    {open && (
      <Dialog title="Recovered unsaved edits" onClose={() => setOpen(false)}
        fallbackFocus={() => reviewRef.current ?? document.querySelector<HTMLElement>(".code-workspace")}
        footer={<Button data-dialog-focus onClick={() => setOpen(false)}>Close</Button>}>
        <p>These edits are kept read-only in this window and will not be saved to any replacement folder.</p>
        <div className="code-recover-actions">
          <Button small onClick={() => void copy(formatOrphanedDraftsText(drafts, projects), "Drafts copied to clipboard.")}>Copy all</Button>
          <Button small onClick={downloadAll}>Download all</Button>
          <Button small tone="danger" onClick={() => { clearOrphanedDrafts(); setOpen(false); }}>Discard all</Button>
          {notice && <span className="code-recover-status" role="status">{notice}</span>}
        </div>
        {error && <p role="alert" className="field-error">{error}</p>}
        {drafts.map(draft => (
          <details key={draft.id} className="code-recover">
            <summary>{draft.path} · {resolveOrphanedProjectName(draft.root.projectId, projects)} · {draft.root.worktreeId} · rev {draft.root.revision.slice(0, 8)}</summary>
            <textarea readOnly aria-label={"Recovered unsaved text in " + draft.path} spellCheck={false} value={draft.text} onFocus={e => e.currentTarget.select()} />
            <div className="code-recover-actions">
              <Button small onClick={() => void copy(draft.text, `Copied ${draft.path}.`)}>Copy</Button>
              <Button small tone="danger" onClick={() => { setNotice(""); setError(""); discardOrphanedDraft(draft.id); }}>Discard</Button>
            </div>
          </details>
        ))}
      </Dialog>
    )}
  </>;
}
