import { FileDiff, MessageSquarePlus, Search, SquarePen, X } from "lucide-react";
import { useState } from "react";
import type { PullFile, ReviewLineComment } from "../../../api/types";
import { pullChanged } from "../model/pullTopics";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { ErrorState, Loading } from "../../../product/ui/states";
import { pullsApi, pullsIn } from "../api";
import { repoPart, usePullRepo } from "./pullRepo";

interface PatchLine {
  text: string;
  /** The line in the new file, for lines that have one. */
  line: number | null;
}

/** Numbers a unified patch by the new file, which is where a review comment lands. */
export function numberedPatch(patch: string): PatchLine[] {
  let next = 0;
  return patch.split("\n").map((text) => {
    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)/.exec(text);
    if (hunk) {
      next = Number(hunk[1]);
      return { text, line: null };
    }
    if (text.startsWith("-")) return { text, line: null };
    const line = next;
    next += 1;
    return { text, line };
  });
}

function FileRow({
  file,
  open,
  drafts,
  readOnly = false,
  openDisabledReason,
  onOpen,
  onViewed,
  onDraft,
}: {
  file: PullFile;
  open: boolean;
  drafts: ReviewLineComment[];
  /** A single commit: comments and viewed marks belong to the whole pull request. */
  readOnly?: boolean;
  /** Tooltip explaining why Open the file is disabled, when it cannot open. */
  openDisabledReason?: string;
  onOpen(): void;
  onViewed(viewed: boolean): void;
  onDraft(comment: ReviewLineComment | { path: string; line: number; body: null }): void;
}) {
  const [writing, setWriting] = useState<{ line: number; text: string } | null>(null);
  return (
    <details open={open && !file.viewed}>
      <summary>
        <FileDiff size={14} aria-hidden />
        <span>{file.path}</span>
        <span className="diff-add">+{file.additions}</span>
        <span className="diff-del">-{file.deletions}</span>
        <IconButton
          label={`Open the file ${file.path}`}
          title={openDisabledReason ?? "Open the file"}
          disabled={Boolean(openDisabledReason)}
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            onOpen();
          }}
        >
          <SquarePen size={14} aria-hidden />
        </IconButton>
        {readOnly ? null : (
          <label className="pull-viewed" onClick={(event) => event.stopPropagation()}>
            <input type="checkbox" aria-label={`Viewed ${file.path}`} checked={file.viewed} onChange={(event) => onViewed(event.target.checked)} />
            Viewed
          </label>
        )}
      </summary>
      {file.patch ? (
        <div className="pull-patch" role="table" aria-label={`Changes in ${file.path}`}>
          {numberedPatch(file.patch).map((row, at) => {
            const kind = row.text.startsWith("+") ? "add" : row.text.startsWith("-") ? "del" : row.text.startsWith("@@") ? "hunk" : "";
            const held = row.line === null ? undefined : drafts.find((draft) => draft.line === row.line);
            return (
              <div key={at}>
                <div className="pull-patch-row" role="row" data-kind={kind || undefined}>
                  {row.line !== null && !readOnly ? (
                    <IconButton label={`Comment on line ${row.line} of ${file.path}`} onClick={() => setWriting({ line: row.line ?? 0, text: "" })}>
                      <MessageSquarePlus size={12} aria-hidden />
                    </IconButton>
                  ) : (
                    <span className="pull-patch-gap" />
                  )}
                  <code>{row.text}</code>
                </div>
                {held ? (
                  <div className="pull-draft">
                    <span>{held.body}</span>
                    <IconButton label={`Discard comment on line ${held.line}`} onClick={() => onDraft({ path: file.path, line: held.line, body: null })}>
                      <X size={12} aria-hidden />
                    </IconButton>
                  </div>
                ) : null}
                {writing && writing.line === row.line ? (
                  <div className="pull-draft-form">
                    <textarea
                      aria-label={`Comment for line ${writing.line}`}
                      rows={2}
                      autoFocus
                      value={writing.text}
                      onChange={(event) => setWriting({ ...writing, text: event.target.value })}
                    />
                    <div className="pull-form-actions">
                      <Button small onClick={() => setWriting(null)}>
                        Cancel
                      </Button>
                      <Button
                        small
                        tone="primary"
                        disabled={!writing.text.trim()}
                        onClick={() => {
                          onDraft({ path: file.path, line: writing.line, body: writing.text });
                          setWriting(null);
                        }}
                      >
                        Add to review
                      </Button>
                    </div>
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : (
        <p className="muted">No diff available</p>
      )}
    </details>
  );
}

/** The changed files, marks of what's been read, and comments held for one review. */
export function PullCode({
  projectId,
  number,
  headBranch,
  shared,
  onReviewed,
}: {
  projectId: string;
  number: number;
  /** The pull request's head branch, to prefer a matching worktree when opening a file. */
  headBranch?: string;
  /** The page already reads the changed files; the tab shows that read, not its own. */
  shared?: ReturnType<typeof useAsync<PullFile[]>>;
  onReviewed(): void;
}) {
  const [revision, setRevision] = useState("");
  const changed = pullChanged(projectId, number);
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const revisions = useAsync(`pull-revisions:${projectId}${repoPart(repoId)}:${number}`, (signal) => api.revisions(projectId, number, signal), { refreshOn: changed });
  const own = useAsync(`pull-files:${projectId}${repoPart(repoId)}:${number}:${revision}`, (signal) =>
    revision ? api.commitFiles(projectId, revision, signal) : shared ? Promise.resolve([]) : api.files(projectId, number, signal),
    { refreshOn: revision ? undefined : changed },
  );
  const files = revision || !shared ? own : shared;
  const [drafts, setDrafts] = useState<ReviewLineComment[]>([]);
  const [body, setBody] = useState("");
  const [find, setFind] = useState("");
  const [busy, setBusy] = useState(false);
  const pushToast = useUi((state) => state.pushToast);
  const projects = useWorkspace((state) => state.projects.data);
  const scopedRepo = repoId && repoId !== projectId ? repoId : undefined;
  const reposRead = useAsync(
    scopedRepo ? `pull-project-repos:${projectId}:true` : `pull-project-repos:${projectId}:false`,
    (signal) => (scopedRepo ? pullsApi.projectRepos(projectId, signal) : Promise.resolve([])),
  );
  const project = projects?.find((entry) => entry.id === projectId);
  const repoUntrusted = scopedRepo
    ? reposRead.data?.find((entry) => entry.id === scopedRepo)?.trusted === false || project?.trusted === false
    : project?.trusted === false;
  if (files.status === "loading") return <Loading label="Loading files" rows={4} />;
  if (files.status === "error") {
    return <ErrorState compact title="Couldn't load the files" failure={files.error} onRetry={files.reload} />;
  }
  const viewed = files.data.filter((file) => file.viewed).length;
  const query = find.trim().toLowerCase();
  const shown = query ? files.data.filter((file) => file.path.toLowerCase().includes(query)) : files.data;
  const names = files.data.map((file) => file.path);
  const sentence = names.length < 2 ? (names[0] ?? "") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
  const mark = (file: PullFile, next: boolean) => {
    api.setViewed(projectId, number, [file.path], next).then(
      () => files.reload(),
      (failure: unknown) => {
        // The service keeps a mark the forge did not save, and its message says so; read the
        // files back so the box shows the mark that is kept instead of snapping back.
        pushToast(`Couldn't mark that. ${toFailure(failure).message}`);
        void files.reload();
      },
    );
  };
  const openFile = async (path: string) => {
    const scopedRepo = repoId && repoId !== projectId ? repoId : undefined;
    const route = parseRoute(window.location.hash);
    if (route.name === "thread") {
      useUi.getState().openFileTab(scopedRepo ? { kind: "thread", path, repoId: scopedRepo } : { kind: "thread", path });
      return;
    }
    try {
      const { worktrees } = await pullsApi.projectWorktrees(projectId, scopedRepo);
      const chosen = (headBranch ? worktrees.find((entry) => entry.branch === headBranch) : undefined)
        ?? worktrees.find((entry) => entry.is_main)
        ?? worktrees[0];
      if (!chosen) {
        pushToast("Couldn't open the file. No worktree found.");
        return;
      }
      useUi.getState().openFileTab({
        kind: "explorer",
        projectId,
        worktreeId: chosen.id,
        path,
        ...(scopedRepo ? { repoId: scopedRepo } : {}),
      });
    } catch (failure) {
      pushToast(`Couldn't open the file. ${toFailure(failure).message}`);
    }
  };
  const submit = async (event: string) => {
    setBusy(true);
    try {
      await api.review(projectId, number, event, body, drafts);
      setDrafts([]);
      setBody("");
      pushToast("Review submitted");
      onReviewed();
    } catch (failure) {
      pushToast(`Couldn't submit the review. ${toFailure(failure).message}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="pull-files">
      {revisions.data && revisions.data.length > 1 ? (
        <select aria-label="Revision" value={revision} onChange={(event) => setRevision(event.target.value)}>
          <option value="">All changes</option>
          {revisions.data.map((commit, at) => (
            <option key={commit.sha} value={commit.sha}>
              {at + 1}. {commit.message} ({commit.sha.slice(0, 7)})
            </option>
          ))}
        </select>
      ) : null}
      <div className="pull-filter">
        <label className="pull-filter-field">
          <Search size={14} aria-hidden />
          <input aria-label="Filter files" placeholder="Filter files" value={find} onChange={(event) => setFind(event.target.value)} />
        </label>
        {revision ? (
          <p className="pull-filter-count" role="status">
            {files.data.length === 1 ? "1 file in this commit" : `${files.data.length} files in this commit`}
          </p>
        ) : (
          <p className="pull-filter-count" role="status">
            {query ? `${shown.length} of ${files.data.length} files` : `Viewed ${viewed} of ${files.data.length}`}
          </p>
        )}
      </div>
      {query && shown.length === 0 ? (
        <div className="pull-files-none">
          <Search size={16} aria-hidden />
          <h2>No files match {"\u201c"}{find.trim()}{"\u201d"}</h2>
          <p>This pull request changes {sentence}.</p>
          <Button icon={<X size={14} aria-hidden />} onClick={() => setFind("")}>
            Clear filter
          </Button>
        </div>
      ) : null}
      {shown.map((file) => {
        const deleted = file.status === "removed" || file.status === "deleted";
        const openDisabledReason = repoUntrusted ? "Repository is untrusted" : deleted ? "File was deleted" : undefined;
        return (
          <FileRow
            key={file.path}
            file={file}
            open={files.data.length <= 5}
            drafts={drafts.filter((draft) => draft.path === file.path)}
            readOnly={revision !== ""}
            openDisabledReason={openDisabledReason}
            onOpen={() => void openFile(file.path)}
            onViewed={(next) => mark(file, next)}
            onDraft={(comment) => {
              const rest = drafts.filter((draft) => !(draft.path === comment.path && draft.line === comment.line));
              setDrafts(comment.body === null ? rest : [...rest, comment as ReviewLineComment]);
            }}
          />
        );
      })}
      {drafts.length > 0 ? (
        <section className="pull-section" aria-label="Review">
          <h3>
            Review, {drafts.length} {drafts.length === 1 ? "comment" : "comments"}
          </h3>
          <textarea aria-label="Review summary" placeholder="Summary" rows={2} value={body} onChange={(event) => setBody(event.target.value)} />
          <div className="pull-form-actions">
            <Button small disabled={busy} onClick={() => void submit("comment")}>
              Submit comments
            </Button>
            <Button small disabled={busy} onClick={() => void submit("approve")}>
              Approve
            </Button>
            <Button small disabled={busy} onClick={() => void submit("request_changes")}>
              Request changes
            </Button>
          </div>
        </section>
      ) : null}
    </div>
  );
}
