import { Lock } from "lucide-react";
import { useEffect, useState } from "react";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { openCodeLocation } from "../../../product/state/navigation/codeNavigation";
import { formatBytes } from "../../../lib/format";
import { useAsync } from "../../../lib/useAsync";
import { useResolvedThreadPath } from "../../../product/composer/useResolvedThreadPath";
import { IssuePanel } from "../../issues";
import { parseFileTab, useUi, type FileTabId, type FileTarget } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { plain } from "../../repos";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { canStartThreadIn, readExplorerFile, startThreadIn, threadPathOf, useExplorer, useFileTabNames } from "../../workspace";
import { EditorLoading } from "../editor/EditorShell";
import { EditorSurface } from "../editor/EditorSurface";
import { useEditorSessions } from "../editor/editorSessions";
import { Viewer } from "./FileViewer";
import { AttachmentViewer } from "./attachment/AttachmentViewer";
import { OutsideFileViewer, fullPathOf, isFullPath } from "./OutsideFileViewer";
import { MissingWorktree } from "./restore/MissingWorktreeRestore";

type ExplorerTarget = Extract<FileTarget, { kind: "explorer" }>;

/** The worktree the thread runs in, if known by the explorer, for read-only/missing checks on a thread file tab. */
function useOwnWorktree(threadId: string): ExplorerWorktree | undefined {
  const thread = useWorkspace((state) => state.threads[threadId]);
  const projectId = thread?.project_id ?? "";
  const kept = useExplorer((state) => state.worktrees[projectId]);
  useEffect(() => {
    if (projectId && !kept) void useExplorer.getState().loadWorktrees(projectId, { thread: threadId });
  }, [projectId, kept, threadId]);
  return (kept?.data?.worktrees ?? []).find(
    (one) =>
      (one.threads ?? []).some((entry) => entry.id === threadId) ||
      (thread?.worktree != null && thread.worktree.path === one.path),
  );
}

/**
 * A file of the thread's own checkout, named by a link in a message or by the thread's worktree in the
 * left bar. The path may be one inside the checkout or a full path outside it, which only reads.
 * `repoName` and `primaryRepo` name the thread's primary repository of a multi-repository thread on that repository's
 * tab: the read, the write and every failure stay the thread's own (the service's absent `repo_id` is the primary), and
 * the chip, the copy path and the line comments say which repository the file is in.
 */
function ThreadFile({ threadId, tabId, path, locked, repoName, repoFolder, primaryRepo, previewRepoId }: { threadId: string; tabId: FileTabId; path: string; locked?: boolean; repoName?: string; repoFolder?: string; primaryRepo?: boolean; previewRepoId?: string }) {
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd);
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? "");
  const ownWorktree = useOwnWorktree(threadId);
  const own = !!ownWorktree?.read_only;
  const missing = ownWorktree?.read_only_reason === "missing" && !!projectId;
  const reveal = useUi((state) => state.fileReveal);
  const consume = useUi((state) => state.consumeFileReveal);
  const revealFile = useUi((state) => state.revealFile);
  const closeTab = useUi((state) => state.closePanelTab);
  // A link that named a line says it once; the line stays for this open.
  const [line, setLine] = useState<number | null>(null);
  useEffect(() => {
    // A reveal that names a repository is that repository's tab's to take, never the thread's own file of the same path.
    if (!reveal || reveal.repoId !== undefined || reveal.threadId !== threadId || reveal.path !== path) return;
    setLine(reveal.line);
    consume(reveal.nonce);
  }, [reveal, threadId, path, consume]);
  const resolved = useResolvedThreadPath(threadId, cwd && !missing ? { threadId, cwd, path, basis: "thread", nonce: 0 } : null);
  const full = fullPathOf(path);
  // A task-folder reference can name another repository of a multi-repository thread. Then its coordinates are that
  // repository's, and the file is that repository's tab, whose read carries the `repo_id` (the primary repository's
  // is the thread's own tab, as it always was).
  const owner = resolved.value?.repo_id;
  const owned = resolved.value?.checkout_path;
  // The primary repository's own tab is never sent elsewhere: it names the repository and keeps the thread's own reads.
  const elsewhere = primaryRepo !== true && owner !== undefined && owner !== projectId && !!owned;
  useEffect(() => {
    if (!elsewhere || owner === undefined || !owned) return;
    revealFile(owned, line, { threadId, cwd: cwd ?? "" }, owner);
    closeTab(tabId);
  }, [elsewhere, owner, owned, line, threadId, cwd, revealFile, closeTab, tabId]);
  if (missing && ownWorktree) {
    return <MissingWorktree target={{ kind: "worktree", projectId, worktreeId: ownWorktree.id }} threadId={threadId} />;
  }
  if (elsewhere) return <Loading label="Opening file" rows={6} />;
  if (resolved.value?.checkout_path) {
    return <Viewer threadId={threadId} tabId={tabId} path={resolved.value.checkout_path} line={line} locked={locked ?? own} {...(repoName === undefined ? {} : { repoName })} {...(repoFolder === undefined ? {} : { repoFolder })} {...(primaryRepo === true ? { primaryRepo: true } : {})} {...(previewRepoId === undefined ? {} : { previewRepoId })} />;
  }
  if (resolved.value && isFullPath(full)) return <OutsideFileViewer threadId={threadId} path={full} />;
  if (resolved.value || resolved.error) return <Empty title={resolved.error?.message ?? "That path is outside this checkout."} />;
  return <Loading label="Loading file" rows={6} />;
}

/**
 * A file of another repository of a multi-repository thread. Its path is relative to that repository and the service resolves it
 * there, so nothing is resolved against the thread's own checkout; a path outside the repository or a repository that is not the
 * thread's comes back from the service as an error the viewer draws.
 */
function RepoFile({ threadId, tabId, path, repoId, repoName, repoFolder }: { threadId: string; tabId: string; path: string; repoId: string; repoName?: string; repoFolder?: string }) {
  const reveal = useUi((state) => state.fileReveal);
  const consume = useUi((state) => state.consumeFileReveal);
  // A comment in Changes or the Review panel names this repository and its repo-relative path: the line it was made on is
  // shown in this repository's file, never in the thread's own file of the same path.
  const [line, setLine] = useState<number | null>(null);
  useEffect(() => {
    if (!reveal || reveal.repoId !== repoId || reveal.threadId !== threadId || reveal.path !== path) return;
    setLine(reveal.line);
    consume(reveal.nonce);
  }, [reveal, repoId, threadId, path, consume]);
  return <Viewer threadId={threadId} tabId={tabId} path={path} line={line} repoId={repoId} {...(repoName === undefined ? {} : { repoName })} {...(repoFolder === undefined ? {} : { repoFolder })} />;
}

/** A file of any worktree, read through the explorer and never written. */
function ReadOnlyFile({ threadId, tabId, target, worktree }: { threadId: string | null; tabId: string; target: ExplorerTarget; worktree: ExplorerWorktree | undefined }) {
  const read = useAsync(`explorer-file:${JSON.stringify([target.projectId, target.worktreeId, target.path, target.repoId ?? null])}`, (signal) =>
    readExplorerFile(target.projectId, target.worktreeId, target.path, signal, target.repoId),
  );
  const file = read.status === "ready" ? read.data : null;
  // Only the drawn banner: this is not the worktree the thread runs in.
  const locked = worktree?.read_only_reason === "locked";
  const notMine = !!worktree && !worktree.is_subfolder && !locked && (threadId === null || !worktree.threads.some((one) => one.id === threadId));
  const names = useFileTabNames(target.projectId, target.worktreeId, threadId);
  const threads = useWorkspace((state) => state.threads);
  // The header says Read-only beside the worktree's name.
  const setLock = useEditorSessions((state) => state.lock);
  const readOnly = threadId === null || notMine || locked;
  useEffect(() => {
    setLock(threadId ?? "", tabId, readOnly);
    return () => setLock(threadId ?? "", tabId, false);
  }, [threadId, tabId, readOnly, setLock]);
  const openInCode = (line: number, column: number) => {
    void openCodeLocation({
      project_id: target.projectId, worktreeId: target.worktreeId, path: target.path,
      line, column, switch_to_ide: true,
      ...(worktree ? { worktreePath: worktree.path } : {}),
      ...(target.repoId ? { repoId: target.repoId } : {}),
    }).catch(() => useUi.getState().pushToast("Couldn’t open this checkout in Code."));
  };
  const banner = threadId === null ? (
    <div className="ed-banner" role="status">
      <Lock size={14} aria-hidden />
      <span>{locked ? "Read-only. This checkout is locked." : worktree?.read_only ? "Read-only. Another session owns this checkout." : "Read-only preview. Open in Code to edit."}</span>
    </div>
  ) : (
    <>
      {locked ? (
        <div className="x2banner" role="status">
          <Lock size={14} aria-hidden />
          <span>This worktree is locked. Files open read-only.</span>
        </div>
      ) : null}
      {notMine ? (
        <div className="ed-banner" role="status">
          <Lock size={14} aria-hidden />
          <div>
            <b>Read-only · not this thread’s worktree.</b>
            {names.worktree ? ` This file is in ${names.worktree}.` : ""}
          </div>
          {worktree && canStartThreadIn(worktree, Object.values(threads)) ? (
            <div className="ed-banner-end">
              <Button small onClick={() => startThreadIn(target.projectId, worktree)}>
                Start a thread here
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </>
  );
  return (
    <div className="explorer-file" data-read-only={readOnly ? "true" : undefined}>
      {/* A text file carries the banner inside the editor, under the folders; any other state shows it first. */}
      {file && file.kind !== "binary" && file.kind !== "too_large" ? null : banner}
      {read.status === "loading" ? (
        <EditorLoading path={target.path} />
      ) : read.status === "error" && read.error.status === 404 ? (
        <Empty title="This file isn't in this worktree." />
      ) : read.status === "error" ? (
        <ErrorState compact title="Couldn't read this file" failure={read.error} onRetry={read.reload} />
      ) : !file ? null : file.kind === "too_large" ? (
        <Empty title={`This file is too large to show here (${formatBytes(file.size)}).`} />
      ) : file.kind === "binary" ? (
        <Empty title={`This file isn't text (${formatBytes(file.size)}).`} />
      ) : (
        <EditorSurface path={target.path} text={file.content} standing="read-only" banner={banner}
          onOpenInCode={openInCode} />
      )}
    </div>
  );
}

/** A file of the explorer's tree. In the worktree this thread runs in it is the thread's own file, with everything that has. */
function ExplorerFile({ threadId, tabId, target }: { threadId: string | null; tabId: FileTabId; target: ExplorerTarget }) {
  const kept = useExplorer((state) => state.worktrees[target.projectId]);
  const cwd = useWorkspace((state) => (threadId ? state.threads[threadId]?.cwd : undefined));
  useEffect(() => {
    if (target.repoId === undefined && !kept) void useExplorer.getState().loadWorktrees(target.projectId, { thread: threadId });
  }, [kept, target.projectId, target.repoId, threadId]);
  if (target.repoId !== undefined) return <ReadOnlyFile threadId={threadId} tabId={tabId} target={target} worktree={undefined} />;
  const worktree = kept?.data?.worktrees.find((one) => one.id === target.worktreeId);
  if (!kept || (kept.loading && !kept.data)) return <Loading label="Loading file" rows={6} />;
  if (worktree?.read_only_reason === "missing") {
    return <MissingWorktree target={{ kind: "worktree", projectId: target.projectId, worktreeId: target.worktreeId }} threadId={threadId} />;
  }
  // The thread's folder may be a subfolder of the worktree (the service roots a worktree at the Git root): the thread names
  // a file relative to its own folder, and reads only what is inside it.
  const own = threadId && worktree && cwd ? threadPathOf(worktree.path, cwd, target.path) : null;
  if (threadId && own !== null) return <ThreadFile threadId={threadId} tabId={tabId} path={own} locked={!!worktree?.read_only} />;
  return <ReadOnlyFile threadId={threadId} tabId={tabId} target={target} worktree={worktree} />;
}

/** What a file tab shows. With no thread open only the explorer's own tabs can show: a thread file has no thread to name it. */
export function FileTab({ id, threadId, repoName: named }: { id: FileTabId; threadId: string | null; /** The repository's name for a tab that names one of a multi-repository thread's, as the panel reads it for the tab's own title. */ repoName?: string }) {
  const target = parseFileTab(id);
  if (!target) return null;
  // The name a chip and a comment carry is the one Changes uses (control characters out), so the same file is one key in Send all.
  const repoName = named === undefined ? undefined : plain(named);
  if (target.kind === "issue") return <IssuePanel tracker={target.tracker} scope={target.scope} issueKey={target.key} />;
  if (target.kind === "worktree") return <MissingWorktree target={target} threadId={threadId} />;
  if (target.kind === "attachment") return <AttachmentViewer attachmentId={target.id} name={target.name} mime={target.mime} />;
  if (target.kind === "thread") {
    if (threadId === null) return null;
    // The primary repository's file is still the thread's own tab, which now names the repository; another repository's tab
    // reads and writes with its repo_id.
    if (target.repoId !== undefined && target.primary !== true) {
      return <RepoFile threadId={threadId} tabId={id} path={target.path} repoId={target.repoId} {...(repoName === undefined ? {} : { repoName })} {...(named === undefined ? {} : { repoFolder: named })} />;
    }
    return <ThreadFile threadId={threadId} tabId={id} path={target.path} {...(repoName === undefined ? {} : { repoName })} {...(named === undefined ? {} : { repoFolder: named })} {...(target.primary === true ? { primaryRepo: true, previewRepoId: target.repoId } : {})} />;
  }
  return <ExplorerFile threadId={threadId} tabId={id} target={target} />;
}
