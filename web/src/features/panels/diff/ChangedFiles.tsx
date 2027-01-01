import { Search } from "lucide-react";
import { useEffect, useMemo, useRef, type KeyboardEvent } from "react";
import type { FileDiff } from "../../../api/types";
import { ChangeLetter } from "../../workspace";
import { Button } from "../../../ui/controls";
import { groupByRepo, plain, RepoGitMenu, threadPrimaryRepoId, type ThreadRepo } from "../../repos";
import { changeOf, isBinaryPatch, renameOf } from "../../../product/diff";

/** What a row says before its name, so the name reads as one phrase. */
const KIND = { modified: "Modified", added: "Added", deleted: "Deleted", renamed: "Renamed", untracked: "Untracked", conflicted: "Conflicted" } as const;

const count = (value: number) => value.toLocaleString("en-US");

/** What a file's row says at its end: its counts, the similarity of a rename, or that it is in conflict. */
function fileNumbers(file: FileDiff): string | { added: string; removed: string } {
  if (file.status === "conflicted") return "conflict";
  if (file.status === "renamed") {
    const similarity = renameOf(file.patch)?.similarity;
    if (similarity != null) return `${similarity}%`;
  }
  // A binary file has no lines to count and its sizes are not reported, so its row ends at its name.
  if (isBinaryPatch(file.patch)) return "";
  return { added: `+${count(file.additions)}`, removed: `−${count(file.deletions)}` };
}

function FilePath({ path }: { path: string }) {
  const split = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  return (
    <span className="nm change-path">
      {split > 0 ? <span>{path.slice(0, split)}</span> : null}
      <strong>{path.slice(split)}</strong>
    </span>
  );
}

/** A renamed file's row names the new path and the old one it came from. */
export function fileName(file: FileDiff): string {
  const from = file.status === "renamed" ? renameOf(file.patch)?.from : null;
  return from ? `${file.path} ← ${from}` : file.path;
}

/** The most files the service lists for one repository (`ThreadRepo.files`); a list this long may be cut short. */
const REPO_FILE_CAP = 200;

/** A changed file as the thread's Changes read answers it: in a multi-repository thread it also carries its `repo_id`, and its path is relative to that repository. */
export type RepoFile = FileDiff & { repo_id?: string };

/**
 * What names one changed file in the list: its repository and its path. Two repositories can each change a `README.md`, so the path
 * alone does not tell them apart; a file with no `repo_id` (a thread in one repository) is keyed by its path alone.
 */
export const fileKey = (file: { path: string; repo_id?: string }): string => (file.repo_id === undefined ? file.path : `${file.repo_id}\u0000${file.path}`);

/** The filter and the changed files, one row each. The row of the file on show is marked, and the arrow keys move between rows. */
export function ChangedFiles({ files, more, selected, filter, onFilter, onPick, onMore, repos, threadId, onRepoChanged }: {
  files: readonly RepoFile[];
  /** How many files the list has not drawn yet; Show adds all of them. */
  more: number;
  /** The `fileKey` of the file on show. */
  selected: string | null;
  filter: string;
  onFilter(value: string): void;
  /** Called with the `fileKey` of the row picked. */
  onPick(key: string): void;
  onMore(): void;
  /** The repositories of a multi-repository thread: the files are then grouped under them. `null` or none keeps one flat list. */
  repos?: readonly ThreadRepo[] | null;
  /** With `repos`: the thread, so each repository's group gets its own Git menu. Without it the groups carry none. */
  threadId?: string;
  /** Called after a Git action in one repository, so the list reads again. */
  onRepoChanged?(): void;
}) {
  const groups = useMemo(() => (repos ? groupByRepo(files, repos) : []), [files, repos]);
  const list = useRef<HTMLDivElement>(null);
  const pendingReveal = useRef<Set<string> | null>(null);
  useEffect(() => {
    const prior = pendingReveal.current;
    if (!prior) return;
    const ordered = groups.length === 0 ? files : groups.flatMap((group) => group.files);
    const firstNewIndex = ordered.findIndex((file) => !prior.has(fileKey(file)));
    if (firstNewIndex < 0) {
      if (more === 0) pendingReveal.current = null;
      return;
    }
    pendingReveal.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && !list.current?.contains(active)) return;
    list.current?.querySelectorAll<HTMLElement>("button.fli")[firstNewIndex]?.focus();
  }, [files, groups, more]);
  const handleMore = () => {
    const active = document.activeElement;
    const focusInside = !active || active === document.body || active === document.documentElement || Boolean(list.current?.contains(active));
    pendingReveal.current = focusInside ? new Set(files.map(fileKey)) : null;
    onMore();
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.defaultPrevented) return;
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    const container = list.current;
    const target = event.target instanceof HTMLElement ? event.target : null;
    if (!container || !target || !container.contains(target) || target.closest('[role="menu"]')) return;
    const rowEl = target.closest<HTMLElement>("button.fli");
    if (!rowEl) return;
    const rows = [...container.querySelectorAll<HTMLElement>("button.fli")];
    const at = rows.indexOf(rowEl);
    if (at < 0) return;
    const next = rows[Math.min(Math.max(at + step, 0), rows.length - 1)];
    if (!next) return;
    event.preventDefault();
    next.focus();
  };
  // A filter can hide the file whose patch is still open. Keep one visible result in the tab sequence.
  const focusKey = files.some((file) => fileKey(file) === selected) ? selected : files[0] ? fileKey(files[0]) : null;
  const row = (file: RepoFile) => {
    const numbers = fileNumbers(file);
    const summary = typeof numbers === "string" ? numbers : `${numbers.added} ${numbers.removed}`;
    return (
      <button
        key={fileKey(file)}
        type="button"
        className={`fli ${fileKey(file) === selected ? "on" : ""}`}
        data-diff-row={file.path}
        aria-current={fileKey(file) === selected || undefined}
        tabIndex={fileKey(file) === focusKey ? 0 : -1}
        title={fileName(file)}
        aria-label={`${KIND[changeOf(file)]} ${fileName(file)}${summary ? `, ${summary}` : ""}`}
        onClick={() => onPick(fileKey(file))}
      >
        <ChangeLetter change={changeOf(file)} />
        {file.status === "renamed" ? <span className="nm">{fileName(file)}</span> : <FilePath path={file.path} />}
        <span className="num">
          {typeof numbers === "string" ? numbers : <>
            <span className="change-add">{numbers.added}</span>{" "}<span className="change-del">{numbers.removed}</span>
          </>}
        </span>
      </button>
    );
  };
  return (
    <div className="fl2">
      <label className="flf">
        <Search size={14} aria-hidden />
        <input type="search" aria-label="Filter files" placeholder="Filter files" value={filter} onChange={(event) => onFilter(event.target.value)} />
      </label>
      <div ref={list} role="group" aria-label="Changed files" onKeyDown={onKeyDown}>
        {groups.length === 0 ? files.map(row) : groups.map((group) => (
          <div key={group.repo?.repo_id ?? "other"} className="fl-repo" role="group" aria-label={group.repo ? `${plain(group.repo.name)} changes` : "Other changed files"}>
            {group.repo ? (
              <h3 className="fl-repo-head">
                <span className="nm">{plain(group.repo.name)}</span>
                <code>{plain(group.repo.branch)}</code>
                <span className="num">{`+${count(group.repo.added)} −${count(group.repo.deleted)}`}</span>
                {(group.repo.files?.length ?? 0) >= REPO_FILE_CAP ? <span className="fl-cap" title="The service lists at most 200 files for a repository.">{`${REPO_FILE_CAP} shown`}</span> : null}
                {threadId ? <RepoGitMenu threadId={threadId} repo={group.repo} primary={repos ? group.repo.repo_id === threadPrimaryRepoId(repos) : undefined} onChanged={onRepoChanged ?? (() => {})} /> : null}
              </h3>
            ) : <h3 className="fl-repo-head"><span className="nm">Other files</span></h3>}
            {group.files.map(row)}
          </div>
        ))}
        {more > 0 ? (
          <div className="x2banner">
            <span>{more === 1 ? "1 more file not shown." : `${more} more files not shown.`}</span>
            <span className="sp" />
            <Button small tone="quiet" onClick={handleMore}>{more === 1 ? "Show 1 more file" : `Show ${more} more files`}</Button>
          </div>
        ) : null}
      </div>
    </div>
  );
}
