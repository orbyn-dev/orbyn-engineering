import { AlertTriangle } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { toFailure } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, StatusPill } from "../../ui/native";
import { reposApi } from "./api";
import type { RepoRow, RepoScan, ScannedFolder } from "./contract";
import { TrustDialog } from "./Dialogs";
import { canPickFolder, pickFolder } from "./folder";
import { plain } from "./model";
import { addReposLabel, canAddScanned, defaultSelectedScanPaths, REFUSED_TEXT } from "./scanModel";

export type ScanMode = "folder" | "workspace";

const PLACEHOLDER: Record<ScanMode, string> = {
  folder: "~/Documents/Github",
  workspace: "~/Documents/Github/orbyn.code-workspace",
};

const workspaceFileName = (file: string) => file.split(/[\\/]/).filter(Boolean).pop() ?? file;

function FolderRow({ folder, added, checked, disabled, onToggle, onTrust }: {
  folder: ScannedFolder;
  added: RepoRow | undefined;
  checked: boolean;
  disabled: boolean;
  onToggle(on: boolean): void;
  onTrust(row: RepoRow): void;
}) {
  const checkboxId = useId();
  const muted = folder.in_project || folder.refused !== null;
  const checkDisabled = disabled || added !== undefined || !canAddScanned(folder);
  return (
    <li
      className="repos-scan-row"
      data-dim={muted || undefined}
      data-refused={folder.refused ?? undefined}
    >
      <input
        id={checkboxId}
        type="checkbox"
        className="repos-scan-check"
        checked={checked}
        disabled={checkDisabled}
        onChange={(event) => onToggle(event.target.checked)}
      />
      <label htmlFor={checkboxId} className="repos-scan-info">
        <span className="repos-scan-name">{plain(folder.name)}</span>
        <code className="repos-scan-path" title={plain(folder.path)}>{plain(folder.path)}</code>
        {folder.refused ? <span className="repos-scan-why">{REFUSED_TEXT[folder.refused]}</span> : null}
      </label>
      <span className="repos-scan-badges">
        {added ? (
          <>
            <StatusPill tone={added.trusted ? "done" : "waiting"} label={added.trusted ? "Added, trusted" : "Added, not trusted"} />
            {!added.trusted ? (
              <NativeButton size="sm" disabled={disabled} aria-label={`Trust… ${plain(added.name)}`} onClick={() => onTrust(added)}>Trust…</NativeButton>
            ) : null}
          </>
        ) : folder.refused ? (
          <>
            <StatusPill tone="waiting" label={`Refused · ${folder.refused}`} />
            <StatusPill tone={folder.source === "code_workspace" ? "preview" : "idle"} label={folder.source === "code_workspace" ? "Workspace" : "Child"} />
          </>
        ) : (
          <>
            {folder.is_git ? (
              <StatusPill tone="done" label="Git" className="repos-pill-ok" />
            ) : (
              <StatusPill tone="idle" label="Plain folder" />
            )}
            <StatusPill tone={folder.source === "code_workspace" ? "preview" : "idle"} label={folder.source === "code_workspace" ? "Workspace" : "Child"} />
            {folder.in_project ? <StatusPill tone="idle" label="In project" /> : null}
          </>
        )}
      </span>
    </li>
  );
}

/**
 * Scan a folder or `.code-workspace` file through the one scan route (`docs/multi-repo.md`). The scan is Person-class and
 * writes nothing; the page reads no disk itself. Addable rows start checked for batch confirmation, while `in_project` and
 * `refused` rows stay disabled with their state pills. Confirming adds each selected folder sequentially and prompts to
 * trust any added untrusted folders afterwards. The newest scan wins: an older answer that arrives late is dropped.
 */
export function ScanDialog({ projectId, projectName, mode = "folder", onClose, onChanged }: {
  projectId: string;
  projectName?: string;
  mode?: ScanMode;
  onClose(): void;
  onChanged(): void;
}) {
  const [path, setPath] = useState("");
  const [scan, setScan] = useState<RepoScan | null>(null);
  const [absent, setAbsent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const [picking, setPicking] = useState(false);
  const [adding, setAdding] = useState(false);
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [added, setAdded] = useState<ReadonlyMap<string, RepoRow>>(new Map());
  const [trustQueue, setTrustQueue] = useState<RepoRow[]>([]);
  const latest = useRef<AbortController | null>(null);
  const writing = useRef(false);
  const closeAfterTrustRef = useRef(false);
  const typed = path.trim();
  useEffect(() => () => latest.current?.abort(), []);

  const run = async () => {
    if (typed === "" || adding || writing.current) return;
    latest.current?.abort();
    const abort = new AbortController();
    latest.current = abort;
    setScanning(true);
    setError(null);
    setAbsent(false);
    try {
      const result = await reposApi().scan(projectId, typed, abort.signal);
      if (abort.signal.aborted || writing.current) return;
      setAbsent(result === null);
      setScan(result);
      setAdded(new Map());
      setTrustQueue([]);
      closeAfterTrustRef.current = false;
      setSelected(new Set(result ? defaultSelectedScanPaths(result.folders) : []));
    } catch (failure) {
      if (abort.signal.aborted || writing.current) return;
      setScan(null);
      setSelected(new Set());
      setError(toFailure(failure).message);
    } finally {
      if (latest.current === abort) setScanning(false);
    }
  };

  const canBrowse = mode === "folder" && canPickFolder();

  const browse = async () => {
    if (!canBrowse || picking || adding) return;
    setPicking(true);
    setError(null);
    try {
      const chosen = await pickFolder();
      if (chosen !== null) setPath(chosen);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "The folder dialog did not open. Type the path instead.");
    } finally {
      setPicking(false);
    }
  };

  const toggle = (folderPath: string, on: boolean) => {
    setSelected((held) => {
      const next = new Set(held);
      if (on) next.add(folderPath);
      else next.delete(folderPath);
      return next;
    });
  };

  const selectedFolders = (() => {
    if (!scan) return [];
    const seen = new Set<string>();
    const list: ScannedFolder[] = [];
    for (const folder of scan.folders) {
      if (!canAddScanned(folder) || added.has(folder.path) || !selected.has(folder.path) || seen.has(folder.path)) continue;
      seen.add(folder.path);
      list.push(folder);
    }
    return list;
  })();

  const selectedCount = selectedFolders.length;

  const addSelected = async () => {
    if (writing.current || scanning || selectedFolders.length === 0) return;
    writing.current = true;
    latest.current?.abort();
    setAdding(true);
    setError(null);
    const newlyAdded: RepoRow[] = [];
    let failedMessage: string | null = null;
    try {
      for (const folder of selectedFolders) {
        try {
          const row = await reposApi().addFolder(projectId, folder.path);
          newlyAdded.push(row);
          setAdded((held) => new Map(held).set(folder.path, row));
          setSelected((held) => {
            const next = new Set(held);
            next.delete(folder.path);
            return next;
          });
        } catch (failure) {
          failedMessage = `Couldn't add ${plain(folder.name)}. ${toFailure(failure).message}`;
          break;
        }
      }
      if (newlyAdded.length > 0) onChanged();
      if (failedMessage) {
        closeAfterTrustRef.current = false;
        setError(failedMessage);
      } else {
        const untrusted = newlyAdded.filter((row) => !row.trusted);
        if (untrusted.length > 0) {
          closeAfterTrustRef.current = true;
          setTrustQueue(untrusted);
        } else {
          onClose();
        }
      }
    } finally {
      writing.current = false;
      setAdding(false);
    }
  };

  const trusted = (row: RepoRow) => {
    const key = [...added.entries()].find(([, entry]) => entry.id === row.id)?.[0];
    if (key !== undefined) setAdded((held) => new Map(held).set(key, { ...row, trusted: true }));
    onChanged();
  };

  const advanceTrust = (repoId: string) => {
    const remaining = trustQueue.filter((entry) => entry.id !== repoId);
    setTrustQueue(remaining);
    if (remaining.length === 0 && closeAfterTrustRef.current) {
      closeAfterTrustRef.current = false;
      onClose();
    }
  };

  const currentTrust = trustQueue[0] ?? null;

  return (
    <>
      <Dialog
        title="Scan a folder for repositories"
        className="repos-dialog repos-scan"
        busy={adding || trustQueue.length > 0}
        onClose={onClose}
        footer={
          <>
            {selectedCount > 0 ? (
              <span className="repos-scan-foot-status">
                {selectedCount} selected · asks to trust after adding
              </span>
            ) : null}
            <NativeButton onClick={onClose} disabled={adding}>Cancel</NativeButton>
            <NativeButton
              variant="primary"
              busy={adding}
              disabled={selectedCount === 0 || scanning}
              aria-disabled={selectedCount === 0 || scanning || adding ? true : undefined}
              onClick={() => void addSelected()}
            >
              {addReposLabel(selectedCount)}
            </NativeButton>
          </>
        }
      >
        <p className="repos-scan-sub">
          Scan a folder or <code>.code-workspace</code> file for repositories to add to{" "}
          {projectName ? <b>{plain(projectName)}</b> : "this project"}. Nothing is added or trusted until you confirm.
        </p>
        <Field label="Folder or .code-workspace file">
          {(field) => (
            <span className="repos-folder-field">
              <input
                {...field}
                data-dialog-focus
                className="dialog-field dialog-field-mono mono"
                value={path}
                placeholder={PLACEHOLDER[mode]}
                spellCheck={false}
                onChange={(event) => setPath(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void run();
                  }
                }}
              />
              {canBrowse ? (
                <NativeButton type="button" busy={picking} disabled={adding} onClick={() => void browse()}>
                  Browse…
                </NativeButton>
              ) : null}
              <NativeButton type="button" disabled={typed === "" || picking || adding} onClick={() => void run()}>
                Scan
              </NativeButton>
            </span>
          )}
        </Field>
        {scan?.code_workspace_file ? (
          <p className="field-hint repos-scan-workspace">
            Workspace file:{" "}
            <span className="mono" title={plain(scan.code_workspace_file)}>
              {plain(workspaceFileName(scan.code_workspace_file))}
            </span>{" "}
            · Scanned folders start untrusted.
          </p>
        ) : null}
        {scanning ? <p className="field-hint" role="status">Reading…</p> : null}
        {error ? <p className="field-error" role="alert">{error}</p> : null}
        {absent ? (
          <p className="field-hint" role="status">
            This version of the service cannot scan a folder. Use Add a folder instead.
          </p>
        ) : null}
        {scan ? (
          <div className="repos-scan-results" role="region" aria-label="Scan results">
            {scan.truncated ? (
              <div className="banner banner-warn repos-scan-banner" role="status">
                <AlertTriangle size={15} aria-hidden />
                <span>Showing the first 64 folders found (truncated at 64). Narrow the path if a repository is missing.</span>
              </div>
            ) : null}
            {scan.folders.length === 0 ? (
              <div className="repos-scan-empty">
                No folders found in <span className="mono">{plain(scan.path)}</span>. Pick another folder or{" "}
                <code>.code-workspace</code> file to scan again.
              </div>
            ) : (
              <ul className="repos-list repos-scan-list">
                {scan.folders.map((folder) => {
                  const addedRow = added.get(folder.path);
                  const addable = canAddScanned(folder);
                  const checked =
                    (!folder.refused && folder.in_project) ||
                    addedRow !== undefined ||
                    (addable && selected.has(folder.path));
                  return (
                    <FolderRow
                      key={`${folder.source}:${folder.path}`}
                      folder={folder}
                      added={addedRow}
                      checked={checked}
                      disabled={adding || scanning}
                      onToggle={(on) => toggle(folder.path, on)}
                      onTrust={(row) => {
                        closeAfterTrustRef.current = false;
                        setTrustQueue([row]);
                      }}
                    />
                  );
                })}
              </ul>
            )}
          </div>
        ) : null}
      </Dialog>
      {currentTrust ? (
        <TrustDialog
          key={currentTrust.id}
          projectId={projectId}
          repo={currentTrust}
          onClose={() => advanceTrust(currentTrust.id)}
          onDone={() => trusted(currentTrust)}
        />
      ) : null}
    </>
  );
}
