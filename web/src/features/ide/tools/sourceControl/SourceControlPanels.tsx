import { ArrowDown, ArrowUp, CloudDownload, GitBranch, GitCommitHorizontal, Loader2, RotateCw, UploadCloud } from "lucide-react";
import type { FileDiff } from "../../../../generated/FileDiff";
import { isMacClient } from "../../../../lib/platform";
import { Dialog } from "../../../../ui/Dialog";
import { Button, IconButton } from "../../../../ui/controls";
import { isUntrackedWorktreeFile } from "./sourceControlApi";
import "./sourceControl.css";

export function ScmHeading({
  syncOp,
  canFetch,
  fetchTip,
  onFetch,
  canPull,
  pullTip,
  onPull,
  canPush,
  pushTip,
  onPush,
  onRefresh,
}: {
  syncOp: string | null;
  canFetch: boolean;
  fetchTip: string;
  onFetch(): void;
  canPull: boolean;
  pullTip: string;
  onPull(): void;
  canPush: boolean;
  pushTip: string;
  onPush(): void;
  onRefresh(): void;
}) {
  return (
    <div className="code-heading">
      <h3>Source Control</h3>
      <IconButton label="Fetch status" title={fetchTip} disabled={!canFetch} busy={syncOp === "fetch"} onClick={onFetch}>
        {syncOp === "fetch" ? <Loader2 size={14} className="spin" aria-hidden /> : <CloudDownload size={14} aria-hidden />}
      </IconButton>
      <IconButton label="Pull" title={pullTip} disabled={!canPull} busy={syncOp === "pull"} onClick={onPull}>
        {syncOp === "pull" ? <Loader2 size={14} className="spin" aria-hidden /> : <ArrowDown size={14} aria-hidden />}
      </IconButton>
      <IconButton label="Push" title={pushTip} disabled={!canPush} busy={syncOp === "push"} onClick={onPush}>
        {syncOp === "push" ? <Loader2 size={14} className="spin" aria-hidden /> : <ArrowUp size={14} aria-hidden />}
      </IconButton>
      <IconButton label="Refresh changes" onClick={onRefresh}>
        <RotateCw size={14} aria-hidden />
      </IconButton>
    </div>
  );
}

export function NonGitEmptyState({
  isSubfolder,
  initNote,
  error,
  syncNotice,
  initBusy,
  initDisabled,
  onInitGit,
  onRefresh,
}: {
  isSubfolder: boolean;
  initNote: string | null;
  error: string;
  syncNotice: string;
  initBusy: boolean;
  initDisabled: boolean;
  onInitGit(): void;
  onRefresh(): void;
}) {
  return (
    <div className="ide-scm-root">
      <div className="code-heading">
        <h3>Source Control</h3>
        <IconButton label="Refresh changes" onClick={onRefresh}>
          <RotateCw size={14} aria-hidden />
        </IconButton>
      </div>
      <div className="ide-scm-empty-state">
        <GitBranch size={24} strokeWidth={1.5} className="ide-scm-empty-icon" aria-hidden="true" />
        <h4>{isSubfolder ? "Subfolder checkout" : "Not a Git repository"}</h4>
        <p>
          {initNote ?? "Initialize a Git repository here to inspect diffs, stage files, and commit changes."}
        </p>
        {error && <p className="ide-scm-inline-error" role="alert">{error}</p>}
        {syncNotice && <p className="ide-scm-notice" role="status">{syncNotice}</p>}
        {!isSubfolder && (
          <Button small tone="primary" busy={initBusy} disabled={initDisabled} onClick={onInitGit}>
            Initialize Git repository
          </Button>
        )}
      </div>
    </div>
  );
}

export function CommitComposer({
  message,
  onChange,
  onCommit,
  canCommit,
  committing,
  inputDisabled,
  guidance,
  showPushPr,
  pushPrDisabled,
  onOpenPushPr,
}: {
  message: string;
  onChange(value: string): void;
  onCommit(): void;
  canCommit: boolean;
  committing: boolean;
  inputDisabled: boolean;
  guidance: string | null;
  showPushPr: boolean;
  pushPrDisabled: boolean;
  onOpenPushPr(): void;
}) {
  const shortcutHint = isMacClient() ? "⌘↵" : "Ctrl+Enter";
  return (
    <div className="ide-scm-composer">
      <textarea
        className="ide-scm-commit-input"
        aria-label="Commit message"
        placeholder={`Commit message (${shortcutHint} to commit)`}
        rows={2}
        value={message}
        disabled={inputDisabled}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
            event.preventDefault();
            onCommit();
          }
        }}
      />
      <div className="ide-scm-composer-actions">
        <Button
          small
          tone="primary"
          busy={committing}
          disabled={!canCommit}
          icon={<GitCommitHorizontal size={13} aria-hidden />}
          onClick={onCommit}
        >
          Commit
        </Button>
        {showPushPr && (
          <Button
            small
            tone="quiet"
            disabled={pushPrDisabled}
            icon={<UploadCloud size={13} aria-hidden />}
            title="Open Commit, Push & PR dialog"
            onClick={onOpenPushPr}
          >
            Push / PR
          </Button>
        )}
      </div>
      {guidance && <p className="ide-scm-hint">{guidance}</p>}
    </div>
  );
}

export function DiscardConfirmDialog({
  target,
  busy,
  locked,
  dirtyInEditor,
  error,
  onCancel,
  onConfirm,
}: {
  target: FileDiff;
  busy: boolean;
  locked: boolean;
  dirtyInEditor: boolean;
  error: string;
  onCancel(): void;
  onConfirm(): void;
}) {
  const untracked = isUntrackedWorktreeFile(target);
  return (
    <Dialog
      title="Discard changes?"
      busy={busy}
      onClose={onCancel}
      footer={(
        <>
          <Button disabled={busy} onClick={onCancel}>
            Cancel
          </Button>
          <Button tone="danger" busy={busy} disabled={locked || dirtyInEditor} onClick={onConfirm}>
            {untracked ? "Delete file" : "Discard changes"}
          </Button>
        </>
      )}
    >
      <p>
        {untracked
          ? `Permanently delete untracked file ${target.path} from disk? This cannot be undone.`
          : `Discard all working-tree changes in ${target.path}? This cannot be undone.`}
      </p>
      {dirtyInEditor && (
        <p className="field-error" role="alert">
          Save or close unsaved editor edits in {target.path} before discarding.
        </p>
      )}
      {error && <p className="field-error" role="alert">{error}</p>}
    </Dialog>
  );
}
