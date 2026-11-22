import { ArrowUp, ChevronRight, Folder, GitBranch } from "lucide-react";
import { useState } from "react";
import { api } from "../../api/client";
import { useAsync } from "../../lib/useAsync";
import { Button, IconButton } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { Empty, ErrorState, Loading } from "./states";

export function FolderBrowser({
  initialPath = null,
  actionLabel,
  busy,
  error,
  onClose,
  onChoose,
}: {
  initialPath?: string | null;
  actionLabel: string;
  busy?: boolean;
  error?: string | null;
  /** When present the same picker opens as a dialog; otherwise it stays inline. */
  onClose?(): void;
  onChoose(path: string): void;
}) {
  const [path, setPath] = useState<string | null>(initialPath);
  const [typed, setTyped] = useState<string | null>(null);
  const listing = useAsync(`browse:${path ?? ""}`, async (signal) => ({
    ...await api.browse(path, signal),
    requested: path,
  }));
  // A changed key may render once before its effect clears the previous answer.
  const data = listing.status === "ready" && listing.data.requested === path ? listing.data : null;
  const ready = data !== null && !listing.refreshing;
  const current = data?.path ?? path ?? "";
  const jump = () => {
    const next = typed?.trim();
    setTyped(null);
    if (next && next !== current) setPath(next);
  };
  const enter = (next: string) => { setTyped(null); setPath(next); };
  const actions = (
    <>
      {onClose ? <Button data-dialog-focus disabled={busy} onClick={onClose}>Cancel</Button> : null}
      <Button
        tone="primary"
        busy={busy}
        disabled={!ready || typed !== null}
        onClick={() => {
          if (ready && data && typed === null) onChoose(data.path);
        }}
      >
        {actionLabel}
      </Button>
    </>
  );
  const content = (
    <>
      {onClose ? <p>Open a folder to look inside it, then add the folder that is shown.</p> : null}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
      <div className={onClose ? "folder-bar" : "browser-bar"}>
        {onClose ? (
          <IconButton label="Up one level" disabled={!ready || !data?.parent || busy || typed !== null} onClick={() => data?.parent && enter(data.parent)}>
            <ArrowUp size={16} aria-hidden />
          </IconButton>
        ) : (
          <Button small icon={<ArrowUp size={16} aria-hidden />} disabled={!ready || !data?.parent || busy || typed !== null} onClick={() => data?.parent && enter(data.parent)}>
            Up
          </Button>
        )}
        <input
          className={`dialog-field dialog-field-mono ${onClose ? "folder-path" : "browser-path"}`}
          aria-label="Folder path"
          value={typed ?? current}
          placeholder="Enter a folder path"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          readOnly={busy}
          onChange={(event) => setTyped(event.target.value)}
          onBlur={jump}
          onKeyDown={(event) => {
            if (event.key === "Enter") { event.preventDefault(); jump(); }
          }}
        />
      </div>
      {listing.status === "error" ? (
        <ErrorState compact title="Couldn't read this folder" failure={listing.error} onRetry={listing.reload} />
      ) : !data ? (
        <Loading label="Loading folders" rows={4} />
      ) : data.entries.length === 0 ? (
        <Empty title="No folders here" />
      ) : (
        <ul className={onClose ? "folder-list" : "browser-list"} aria-label="Folders">
          {data.entries.map((entry) => (
            <li key={entry.path}>
              <button type="button" className={onClose ? "folder-row" : undefined} disabled={!ready || busy || typed !== null} onClick={() => enter(entry.path)}>
                {entry.is_git && !onClose ? <GitBranch size={16} aria-hidden /> : <Folder size={16} aria-hidden />}
                <span>{entry.name}</span>
                {onClose ? <ChevronRight size={16} aria-hidden /> : entry.is_git ? <span className="row-meta">Git repository</span> : null}
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  );
  return onClose ? (
    <Dialog title="Browse this computer" onClose={onClose} busy={busy} className="folder-dialog" footer={actions}>
      {content}
    </Dialog>
  ) : (
    <div className="browser">
      {content}
      <div className="browser-foot">{actions}</div>
    </div>
  );
}
