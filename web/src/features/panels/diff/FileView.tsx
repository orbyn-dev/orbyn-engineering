import { MoreHorizontal, SquarePen } from "lucide-react";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import type { FileDiff } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ErrorState } from "../../../product/ui/states";
import { Button, IconButton } from "../../../ui/controls";
import { ChangeLetter } from "../../workspace";
import { readThreadFile } from "../api";
import { checkoutPath, openChanged } from "./openChanged";
import { FilePreview, previewKind } from "../../../product/filePreview";
import { Markdown } from "../../content";
import { fileName } from "./ChangedFiles";
import { MenuButton } from "./ChangesHeader";
import {
  Patch,
  changeOf,
  isBinaryPatch,
  renameOf,
  singleHunkPatch,
  type DiffLine,
  type Hunk,
  type PatchActions,
} from "../../../product/diff";

const count = (value: number) => value.toLocaleString("en-US");

/** A Markdown file as the reader will see it, read from the checkout. */
function Rendered({ threadId, cwd, path, repoId }: { threadId: string; cwd: string; path: string; repoId?: string }) {
  const read = useAsync(`diff-rendered:${JSON.stringify([threadId, cwd, path, repoId ?? null])}`, async (signal) => {
    // A file of another repository goes as its repo-relative path with that repository's `repo_id`; the service resolves it in that worktree.
    const inside = repoId === undefined ? await checkoutPath(threadId, cwd, path, signal) : path;
    return inside === null ? null : readThreadFile(threadId, inside, signal, repoId);
  });
  if (read.status === "error") return <ErrorState compact title="Couldn't read this file" failure={read.error} onRetry={read.reload} />;
  if (read.status === "loading") return <div className="md2" role="status"><span className="sr-only">Loading file</span></div>;
  if (!read.data || read.data.binary) return <p className="x2note t3">This file can't be shown rendered.</p>;
  return (
    <div className="md2">
      <FilePreview kind="markdown" text={read.data.content} renderMarkdown={(md) => <Markdown text={md} />} />
    </div>
  );
}

/** Rendered or Source for a Markdown file. The choice is kept for the type. */
function RenderToggle({ rendered }: { rendered: boolean }) {
  const setPrefs = useUi((state) => state.setPrefs);
  return (
    <span className="segx x2seg" role="radiogroup" aria-label="View" title={rendered ? "Switch to Source to comment on lines" : undefined}>
      {([[true, "Rendered"], [false, "Source"]] as const).map(([value, label]) => (
        <button key={label} type="button" role="radio" aria-checked={rendered === value} className={rendered === value ? "on" : ""}
          onClick={() => setPrefs({ diffMarkdownRendered: value })}>
          {label}
        </button>
      ))}
    </span>
  );
}

/** One file of the change: its header, then its lines, or the one line that says why there are none. */
export function FileView({ file, lines, threadId, origin, needle, current, full, split, onShowAll, canRender, bar, edits, staged, narrow, repoName, repoId, fileRepoId, primaryRepoId }: {
  file: FileDiff;
  /** The repository the file is in, named before its path in a multi-repository thread. */
  repoName?: string;
  lines: readonly DiffLine[];
  threadId: string;
  origin: string;
  needle: string;
  current: { row: number; start: number } | null;
  full: boolean;
  split: boolean;
  onShowAll(): void;
  /** The checkout holds this file as the change leaves it, so it can be drawn rendered. */
  canRender: boolean;
  /** The find bar, when it is open: it sits between the file's header and its lines. */
  bar?: ReactNode;
  /** The working tree can be changed from here: set for the Working tree scope, with whitespace shown. */
  edits?: { revert(path: string, hunk: Hunk, repoId?: string): Promise<void>; saveLine(path: string, number: number, was: string, next: string, repoId?: string): Promise<boolean> };
  /** Set for the Staged scope: lists staged-only hunks with Unstage hunk and Copy hunk while disabling line edits. */
  staged?: { unstage(path: string, patch: string, repoId?: string): Promise<void>; disabledTip?: string };
  /** The file's repository when it is not the thread's primary one: sent as `repo_id` on the read and the write of an edit. Absent for the primary. */
  repoId?: string;
  /** The file's repository when it is not the thread's primary one: a comment made here names it and stays on this
   *  repository's file, where `repoId` above is only what a service call names. Absent for the primary, whose file belongs to
   *  the thread's own checkout, and on an ordinary thread. */
  fileRepoId?: string;
  /** The file's repository when it is the thread's primary one: its tab names it and still reads and writes as the thread's own. */
  primaryRepoId?: string;
  narrow?: boolean;
}) {
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd ?? "");
  const header = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const heading = header.current;
    const scroller = heading?.closest<HTMLElement>(".x2main");
    if (!heading || !scroller) return;
    // The toolbar wraps at narrow widths. A previous Find match and a focused gutter must clear every row.
    const measure = () => { scroller.style.setProperty("--patch-header-height", `${heading.offsetHeight}px`); };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(heading);
    return () => {
      observer?.disconnect();
      scroller.style.removeProperty("--patch-header-height");
    };
  }, []);
  const renderedPref = useUi((state) => state.diffMarkdownRendered);
  const binary = isBinaryPatch(file.patch);
  const markdown = previewKind(file.path) === "markdown" && canRender && file.status !== "deleted" && !binary;
  const rendered = markdown && renderedPref;
  const conflict = file.status === "conflicted";
  // A file of another repository opens as a tab of that repository through the same resolve path as the
  // primary's: the request names its `repo_id`, so the service resolves the path in that repository's
  // worktree rather than in the primary checkout. It has no outside editor route of its own. The primary
  // repository's file opens as its own tab when a tab is what is wanted (a binary file's Open), which names
  // it and reads as the thread's own; its Open in editor still opens the outside editor, as it always has.
  // A resolved path can open a global tab or launch an editor. Retire pending reads
  // when this view leaves its checkout, even if the user returns to the same file.
  const openScope = useRef<AbortController | null>(null);
  useLayoutEffect(() => {
    const scope = new AbortController();
    openScope.current = scope;
    return () => { scope.abort(); };
  }, [threadId, cwd, file.path, repoId, primaryRepoId]);
  const open = async (as: "code" | "editor" | "tab") => {
    const signal = openScope.current?.signal;
    if (!signal || signal.aborted) return;
    await openChanged(threadId, cwd, file.path, as, repoId, as === "tab" ? primaryRepoId : undefined, signal);
  };
  // A deleted or conflicted file has no lines to write back to; in Staged scope, hunks can still be unstaged.
  const actions: PatchActions | undefined = staged && !conflict
    ? {
        revertible: false,
        stagedScope: true,
        linesEditable: file.status !== "deleted",
        unstage: staged.disabledTip ? undefined : (hunk) => staged.unstage(file.path, singleHunkPatch(file.patch, hunk), repoId),
        unstageDisabledTip: staged.disabledTip,
      }
    : edits && file.status !== "deleted" && !conflict
      ? { revertible: file.status !== "added" && file.status !== "copied", revert: (hunk) => edits.revert(file.path, hunk, repoId), saveLine: (number, was, next) => edits.saveLine(file.path, number, was, next, repoId) }
      : undefined;
  return (
    <div className="x2file" data-diff-file={file.path}>
      <div className="fh2" ref={header}>
        <ChangeLetter change={changeOf(file)} />
        {repoName ? <span className="repo-pill" title={repoName}>{repoName}</span> : null}
        <span className="nm" title={fileName(file)}>{file.path}</span>
        {markdown ? <RenderToggle rendered={rendered} /> : null}
        {conflict ? (
          <span className="num">conflict</span>
        ) : binary ? null : (
          <span className="num">
            +{count(file.additions)} <span className="r">−{count(file.deletions)}</span>
          </span>
        )}
        <IconButton label={binary ? "Open" : "Open in External Editor"} onClick={() => void open(binary ? "tab" : "editor")}>
          <SquarePen size={14} aria-hidden />
        </IconButton>
        <MenuButton
          menuLabel={`Actions for ${file.path}`}
          align="end"
          items={[
            ...(file.status === "deleted" ? [] : [{ label: "Open in Code", onSelect: () => void open("code") }]),
            ...(file.status === "deleted" ? [] : [{ label: "Open in tab", onSelect: () => void open("tab") }]),
            { label: "Open in External Editor", onSelect: () => void open("editor") },
            { label: "Copy path", onSelect: () => void navigator.clipboard?.writeText(file.path).then(() => useUi.getState().pushToast("Path copied")) },
          ]}
        >
          {(props) => (
            <IconButton label={`Actions for ${file.path}`} className="fmore" {...props}>
              <MoreHorizontal size={14} aria-hidden />
            </IconButton>
          )}
        </MenuButton>
      </div>
      {bar}
      {rendered ? (
        <Rendered threadId={threadId} cwd={cwd} path={file.path} repoId={repoId} />
      ) : binary ? (
        <div className="x2banner">
          <span>Binary file changed.</span>
          <span className="sp" />
          <Button small tone="quiet" onClick={() => void open("tab")}>Open</Button>
        </div>
      ) : lines.length === 0 ? (
        <p className="x2note t3">
          {file.status === "renamed" && renameOf(file.patch) ? "Renamed, no changes to the lines" : "No text changes to show."}
        </p>
      ) : (
        <Patch lines={lines} path={file.path} threadId={threadId} origin={origin} needle={needle} current={current}
          full={full} split={split} onShowAll={onShowAll} actions={actions} staging={file.hunk_staging} narrow={narrow}
          repoId={fileRepoId} repoName={repoName} />
      )}
    </div>
  );
}
