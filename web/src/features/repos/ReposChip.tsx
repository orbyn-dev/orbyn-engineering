import { Check, Copy, FolderGit2, Plus, X } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type { Thread } from "../../api/types";
import { toFailure } from "../../lib/useAsync";
import { useLayoutWidth } from "../../lib/useLayout";
import { useUi } from "../../product/state/ui";
import { ContextMenu, NativeButton, StatusPill } from "../../ui/native";
import { ActionDialog } from "./ActionDialog";
import { chooseRepo } from "./choice";
import { ToolbarPopover } from "../pulls";
import { reposApi, useRepos, useTaskFolder, useThreadRepos } from "./api";
import type { ThreadRepo } from "./contract";
import { canJoinThread, plain } from "./model";
import "./repos.css";

/** The task folder's path as text, with a button that copies it. Nothing here opens it, links it or runs it. */
function TaskFolderLine({ root, branch, count, max }: { root: string; branch: string; count: number; max: number }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(root);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopied(false);
    }
  };
  return (
    <div className="repos-task" aria-label="Task folder">
      <span className="repos-task-label">Task folder</span>
      <code className="repos-path" title={plain(root)}>{plain(root)}</code>
      <NativeButton
        variant="ghost"
        size="sm"
        className="icon-btn"
        aria-label={copied ? "Copied" : "Copy task folder path"}
        title={copied ? "Copied" : "Copy task folder path"}
        icon={copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
        onClick={() => void copy()}
      />
      <span className="field-hint repos-task-branch">
        <span className="repos-task-branch-label">One branch for every repository:</span>{" "}
        <code className="repos-branch" title={plain(branch)}>{plain(branch)}</code>
      </span>
      <span className="field-hint">{count} of {max} repositories</span>
    </div>
  );
}

export function RepoList({ thread, repos, reload }: { thread: Thread; repos: ThreadRepo[]; reload(): void }) {
  const pushToast = useUi((state) => state.pushToast);
  const { view, settled, loading, error, reload: reloadRepos } = useRepos(thread.project_id);
  // The folder is read again after an add: its repository count is the service's.
  const [added, setAdded] = useState(0);
  const task = useTaskFolder(thread.id, added);
  const [menuOpen, setMenuOpen] = useState(false);
  const popRef = useRef<HTMLDivElement>(null);
  const addButtonRef = useRef<HTMLButtonElement>(null);
  const retryButtonRef = useRef<HTMLButtonElement>(null);
  const retryFocusRef = useRef(false);
  const addStatusId = useId();
  const [busy, setBusy] = useState(false);
  const [leaving, setLeaving] = useState<ThreadRepo | null>(null);
  // The project's own repository is the primary; when the list does not hold it, the first is.
  const primaryId = (repos.find((entry) => entry.repo_id === thread.project_id) ?? repos[0])?.repo_id;
  const limit = view?.max_per_thread ?? 8;
  const isLoading = loading || !settled;
  const atLimit = !isLoading && error === null && repos.length >= limit;
  const candidates = !isLoading && error === null && view !== null
    ? view.repositories.filter((row) => canJoinThread(row) && !repos.some((entry) => entry.repo_id === row.id))
    : [];
  const completedEmpty = !isLoading && error === null && view !== null && !atLimit && candidates.length === 0;
  const ineligibleRemaining = completedEmpty
    && view.repositories.some((row) => !repos.some((entry) => entry.repo_id === row.id) && !canJoinThread(row));
  const limitMessage = limit === 1
    ? "This thread is already at the limit of 1 repository."
    : `This thread is already at the limit of ${limit} repositories.`;
  const emptyMessage = ineligibleRemaining
    ? "No other trusted, ready Git repositories are available to add."
    : "Every trusted repository of the project is already in this thread.";
  const addTitle = isLoading
    ? "Loading project repositories…"
    : error !== null
      ? "Couldn't load project repositories."
      : atLimit
        ? limitMessage
        : completedEmpty
          ? emptyMessage
          : undefined;
  const hasStatus = isLoading || error !== null || atLimit || completedEmpty;
  const failureDetail = error ? plain(error.message) : "";

  useLayoutEffect(() => {
    if (!retryFocusRef.current) return;
    const active = document.activeElement;
    if (isLoading) {
      if (!active || active === document.body) {
        popRef.current?.focus();
      }
      return;
    }
    retryFocusRef.current = false;
    if (active && active !== document.body && active !== popRef.current) {
      return;
    }
    if (error !== null) {
      retryButtonRef.current?.focus();
    } else if (addButtonRef.current && !addButtonRef.current.disabled) {
      addButtonRef.current.focus();
    } else {
      popRef.current?.focus();
    }
  }, [isLoading, error, atLimit, candidates.length]);

  const add = async (repoId: string) => {
    if (busy) return;
    setBusy(true);
    try {
      await reposApi().addThreadRepo(thread.id, repoId);
      setAdded((count) => count + 1);
      reload();
    } catch (failure) {
      pushToast(`Couldn't add it. ${toFailure(failure).message}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div ref={popRef} className="repos-pop" tabIndex={-1}>
      <div className="repos-pop-head">{repos.length === 1 ? "Working in 1 repository" : `Working in ${repos.length} repositories`}</div>
      {task ? <TaskFolderLine root={task.root} branch={task.branch} count={task.repos.length} max={task.max_per_thread} /> : null}
      <ul>
        {repos.map((entry) => (
          <li key={entry.repo_id} className="repos-pop-row">
            <span className="repos-name" title={plain(entry.name)}>{plain(entry.name)}</span>
            <span className="repos-counts"><span aria-label={`${entry.added} added`}>+{entry.added}</span> <span aria-label={`${entry.deleted} deleted`}>−{entry.deleted}</span></span>
            <code className="repos-branch" title={plain(entry.branch)}>{plain(entry.branch)}</code>
            <StatusPill tone={entry.trusted ? "done" : "waiting"} label={entry.trusted ? "Trusted" : "Not trusted"} />
            {entry.repo_id === primaryId ? null : (
              <NativeButton
                variant="ghost"
                size="sm"
                className="icon-btn"
                aria-label={`Remove ${plain(entry.name)} from this thread`}
                title={`Remove ${plain(entry.name)} from this thread`}
                icon={<X size={14} aria-hidden />}
                onClick={() => setLeaving(entry)}
              />
            )}
          </li>
        ))}
      </ul>
      <NativeButton
        ref={addButtonRef}
        variant="ghost"
        size="sm"
        className="repos-pop-add"
        busy={busy || isLoading}
        disabled={busy || isLoading || error !== null || atLimit || candidates.length === 0}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        aria-describedby={hasStatus ? addStatusId : undefined}
        title={addTitle}
        icon={<Plus size={14} aria-hidden />}
        onClick={() => setMenuOpen(true)}
      >
        Add a repository to this thread…
      </NativeButton>
      {isLoading ? (
        <p id={addStatusId} className="field-hint repos-pop-status" role="status">
          Loading repositories…
        </p>
      ) : null}
      {!isLoading && error !== null ? (
        <div id={addStatusId} className="repos-pop-error" role="alert">
          <span className="field-error">
            Couldn't load project repositories.{failureDetail ? ` ${failureDetail}` : ""}
          </span>
          <NativeButton
            ref={retryButtonRef}
            variant="secondary"
            size="sm"
            onClick={() => {
              if (document.activeElement === retryButtonRef.current) {
                retryFocusRef.current = true;
              }
              reloadRepos();
            }}
          >
            Retry
          </NativeButton>
        </div>
      ) : null}
      {atLimit ? (
        <p id={addStatusId} className="field-hint repos-pop-status">
          {limitMessage}
        </p>
      ) : null}
      {completedEmpty ? (
        <p id={addStatusId} className="field-hint repos-pop-status">
          {emptyMessage}
        </p>
      ) : null}
      <p className="field-hint">Each repository has its own branch for this thread</p>
      {leaving ? (
        <ActionDialog title={`Remove ${plain(leaving.name)} from this thread?`} confirmLabel="Remove" tone="danger" cancelFocus onClose={() => setLeaving(null)}
          onConfirm={async () => {
            await reposApi().removeThreadRepo(thread.id, leaving.repo_id);
            chooseRepo(thread.id, null);
            setAdded((count) => count + 1);
            reload();
          }}>
          <p>The thread stops working in {plain(leaving.name)}. The repository stays in the project.</p>
          <p className="field-hint">If it holds changes, commit or discard them first.</p>
        </ActionDialog>
      ) : null}
      <ContextMenu
        anchorRef={addButtonRef}
        open={menuOpen}
        ariaLabel="Repositories"
        sections={[{
          id: "candidates",
          items: candidates.map((row) => ({
            id: row.id,
            label: plain(row.name),
            onSelect: () => { void add(row.id); },
          })),
        }]}
        onClose={() => setMenuOpen(false)}
      />
    </div>
  );
}

/**
 * The header's Repos chip: "Repos 2" for a thread that works in several repositories, and nothing for any other thread. It
 * opens one row per repository as a popover, or a bottom sheet on a phone.
 */
export function ReposChip({ thread }: { thread: Thread }) {
  const { repos, reload } = useThreadRepos(thread.id);
  const [open, setOpen] = useState<{ anchor: HTMLElement; sheet: boolean } | null>(null);
  const sheet = useLayoutWidth() === "phone";
  if (!repos || repos.length < 2) return null;
  return (
    <>
      <NativeButton
        variant="ghost"
        size="sm"
        className="repos-chip"
        aria-label={`Repos ${repos.length}`}
        aria-haspopup="dialog"
        aria-expanded={open !== null}
        icon={<FolderGit2 size={14} aria-hidden />}
        onClick={(event) => setOpen(open ? null : { anchor: event.currentTarget, sheet })}
      >
        Repos {repos.length}
      </NativeButton>
      {open ? (
        <ToolbarPopover anchor={open.anchor} label="Repositories" layout={open.sheet ? "sheet" : "popover"} width={392} closeNow={open.sheet && !sheet} onClose={() => setOpen(null)}>
          {(dismiss) => open.sheet ? (
            <>
              <div className="pulls-sheet-top" data-sheet-handle>
                <span className="pulls-grab" aria-hidden />
                <div className="pulls-sheet-head"><b>Repositories</b><NativeButton variant="ghost" size="sm" className="icon-btn" aria-label="Close" title="Close" icon={<X size={14} aria-hidden />} onClick={dismiss} /></div>
              </div>
              <div className="pulls-sheet-body"><RepoList thread={thread} repos={repos} reload={reload} /></div>
            </>
          ) : <RepoList thread={thread} repos={repos} reload={reload} />}
        </ToolbarPopover>
      ) : null}
    </>
  );
}
