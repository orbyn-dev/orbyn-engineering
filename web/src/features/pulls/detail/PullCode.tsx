import { useSubmissionState, type ReviewRevision } from "./reviewRevision";
import { ProviderNotice } from "./ProviderNotice";
import { allows, canRequestChanges, matchedReviewHead, PullHost, reviewHead, scopedHost } from "./pullHost";
import { FileDiff, MessageSquarePlus, Search, SquarePen, X } from "lucide-react";
import { useContext, useEffect, useId, useRef, useState } from "react";
import type { PullFile, ReviewLineComment } from "../../../api/types";
import { pullChanged } from "../model/pullTopics";
import { numberRows, parsePatch, splitRows, type Row, type SplitPair } from "../../../lib/diffPatch";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { DisclosureRow, NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { ErrorState, Loading } from "../../../product/ui/states";
import { openCodeLocation } from "../../../product/state/navigation/codeNavigation";
import { pullsApi, pullsIn } from "../api";
import { repoPart, useFileList, useFileReader, useFilesRetryFocus, usePullRepo } from "./pullRepo";
import "../styles/pulls-code.css";

/** Numbers old and new lines of a unified patch, preserving hunk headers. */
export function unifiedPatch(patch: string): Row[] {
  const parsed = parsePatch(patch);
  if (parsed.length > 0) return numberRows(parsed);
  const lines = patch.split("\n");
  if (lines.at(-1) === "") lines.pop();
  let newNext = 0;
  let oldNext = 0;
  return lines.map((text, at) => {
    if (text.startsWith("+")) return { line: { kind: "add", text }, oldNo: null, newNo: newNext++, at };
    if (text.startsWith("-")) return { line: { kind: "del", text }, oldNo: oldNext++, newNo: null, at };
    if (text.startsWith("\\")) return { line: { kind: "meta", text }, oldNo: null, newNo: null, at };
    return { line: { kind: "ctx", text }, oldNo: oldNext++, newNo: newNext++, at };
  });
}

/** Pairs old and new lines for a split diff, preserving hunk headers across both columns. */
function splitPatch(patch: string): SplitPair[] {
  return splitRows(unifiedPatch(patch));
}

function FileRow({
  file,
  open,
  onOpenChange,
  layout = "unified",
  drafts,
  readOnly = false,
  openDisabledReason,
  onOpen,
  onViewed,
  onDraft,
}: {
  file: PullFile;
  open: boolean;
  onOpenChange(open: boolean): void;
  layout?: "unified" | "split";
  drafts: ReviewLineComment[];
  /** A single commit: comments and viewed marks belong to the whole pull request. */
  readOnly?: boolean;
  /** Tooltip explaining why Open the file is disabled, when it cannot open. */
  openDisabledReason?: string;
  onOpen(line?: number | null): void;
  onViewed?(viewed: boolean): void;
  onDraft(comment: ReviewLineComment | { path: string; line: number; body: null }): void;
}) {
  const [writing, setWriting] = useState<{ line: number; text: string } | null>(null);
  const commentButtons = useRef(new Map<number, HTMLButtonElement>());
  const restoreLine = useRef<number | null>(null);
  const bindCommentButton = (line: number) => (node: HTMLButtonElement | null) => {
    if (node) commentButtons.current.set(line, node);
    else commentButtons.current.delete(line);
  };
  const closeWriting = (line: number) => { restoreLine.current = line; setWriting(null); };
  useEffect(() => {
    const line = restoreLine.current;
    if (line === null) return;
    restoreLine.current = null;
    if (!document.activeElement || document.activeElement === document.body) commentButtons.current.get(line)?.focus();
  }, [writing, drafts]);
  const renderDraftControls = (held: ReviewLineComment | undefined, targetLine: number | null) => (
    <>
      {held ? (
        <div className="pull-draft">
          <span>{held.body}</span>
          <IconButton label={`Discard comment on line ${held.line}`} onClick={() => { restoreLine.current = held.line; onDraft({ path: file.path, line: held.line, body: null }); }}>
            <X size={12} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      {writing && targetLine !== null && writing.line === targetLine ? (
        <div className="pull-draft-form" onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeWriting(writing.line); } }}>
          <textarea
            aria-label={`Comment for line ${writing.line}`}
            rows={2}
            autoFocus
            value={writing.text}
            onChange={(event) => setWriting({ ...writing, text: event.target.value })}
          />
          <div className="pull-form-actions">
            <Button small onClick={() => closeWriting(writing.line)}>
              Cancel
            </Button>
            <Button
              small
              tone="primary"
              disabled={!writing.text.trim()}
              onClick={() => {
                const line = writing.line;
                onDraft({ path: file.path, line, body: writing.text });
                closeWriting(line);
              }}
            >
              Add to review
            </Button>
          </div>
        </div>
      ) : null}
    </>
  );
  const splitCell = (row: Row | null, side: "old" | "new") => {
    if (!row) return <div className="pull-split-cell" data-empty="true" role="cell" aria-hidden="true" />;
    const kind = row.line.kind === "add" ? "add" : row.line.kind === "del" ? "del" : "";
    const lineNo = side === "old" ? row.oldNo : row.newNo;
    const prefix = row.line.kind === "add" ? "+" : row.line.kind === "del" ? "-" : "";
    const text = row.line.text.slice(1);
    return (
      <div className="pull-split-cell" role="cell" data-kind={kind || undefined}>
        {side === "new" && lineNo !== null && !openDisabledReason ? (
          <button
            type="button"
            className="pull-split-num"
            aria-label={`Open ${file.path} at line ${lineNo} in Code`}
            title={`Open ${file.path}:${lineNo} in Code`}
            onClick={() => onOpen(lineNo)}
          >
            {lineNo}
          </button>
        ) : (
          <span className="pull-split-num">{lineNo ?? ""}</span>
        )}
        {side === "new" && row.newNo !== null && !readOnly ? (
          <IconButton ref={bindCommentButton(row.newNo)} label={`Comment on line ${row.newNo} of ${file.path}`} onClick={() => setWriting({ line: row.newNo ?? 0, text: "" })}>
            <MessageSquarePlus size={12} aria-hidden />
          </IconButton>
        ) : (
          <span className="pull-patch-gap" />
        )}
        <span className="pull-split-prefix">{prefix}</span>
        <code>{text || " "}</code>
      </div>
    );
  };
  return (
    <DisclosureRow
      open={open}
      onOpenChange={onOpenChange}
      title={
        <>
          <FileDiff size={14} aria-hidden />
          <span>{file.path}</span>
        </>
      }
      meta={
        <>
          <span className="diff-add">+{file.additions}</span>
          <span className="diff-del">-{file.deletions}</span>
        </>
      }
      action={
        <>
          <IconButton
            label={`Open in Code: ${file.path}`}
            title={openDisabledReason ?? "Open in Code"}
            disabled={Boolean(openDisabledReason)}
            onClick={() => onOpen(null)}
          >
            <SquarePen size={14} aria-hidden />
          </IconButton>
          {readOnly || !onViewed ? null : (
            <label className="pull-viewed">
              <input type="checkbox" aria-label={`Viewed ${file.path}`} checked={file.viewed} onChange={(event) => onViewed(event.target.checked)} />
              Viewed
            </label>
          )}
        </>
      }
    >
      {file.patch ? (
        layout === "split" ? (
          <div className="pull-patch pull-patch-split" role="table" aria-label={`Changes in ${file.path}`}>
            {splitPatch(file.patch).map((pair, at) => {
              if (pair.left && (pair.left.line.kind === "hunk" || pair.left.line.kind === "meta")) {
                return (
                  <div key={at}>
                    <div className="pull-patch-row pull-split-hunk" role="row" data-kind={pair.left.line.kind}>
                      <code>{pair.left.line.text}</code>
                    </div>
                  </div>
                );
              }
              const rightLine = pair.right?.newNo ?? null;
              const held = rightLine === null ? undefined : drafts.find((draft) => draft.line === rightLine);
              return (
                <div key={at}>
                  <div className="pull-split-row" role="row">
                    {splitCell(pair.left, "old")}
                    {splitCell(pair.right, "new")}
                  </div>
                  {renderDraftControls(held, rightLine)}
                </div>
              );
            })}
          </div>
        ) : (
          <div className="pull-patch" role="table" aria-label={`Changes in ${file.path}`}>
            {unifiedPatch(file.patch).map((row) => {
              const kind = row.line.kind === "add" || row.line.kind === "del" || row.line.kind === "hunk" ? row.line.kind : "";
              const targetLine = row.newNo;
              const held = targetLine === null ? undefined : drafts.find((draft) => draft.line === targetLine);
              return (
                <div key={row.at}>
                  <div className="pull-patch-row" role="row" data-kind={kind || undefined}>
                    <span className="pull-patch-num" data-side="old">{row.oldNo ?? ""}</span>
                    {row.newNo !== null && !openDisabledReason ? (
                      <button
                        type="button"
                        className="pull-patch-num"
                        data-side="new"
                        aria-label={`Open ${file.path} at line ${row.newNo} in Code`}
                        title={`Open ${file.path}:${row.newNo} in Code`}
                        onClick={() => onOpen(row.newNo)}
                      >
                        {row.newNo}
                      </button>
                    ) : (
                      <span className="pull-patch-num" data-side="new">{row.newNo ?? ""}</span>
                    )}
                    {targetLine !== null && !readOnly ? (
                      <IconButton ref={bindCommentButton(targetLine)} label={`Comment on line ${targetLine} of ${file.path}`} onClick={() => setWriting({ line: targetLine, text: "" })}>
                        <MessageSquarePlus size={12} aria-hidden />
                      </IconButton>
                    ) : (
                      <span className="pull-patch-gap" />
                    )}
                    <code>{row.line.text}</code>
                  </div>
                  {renderDraftControls(held, targetLine)}
                </div>
              );
            })}
          </div>
        )
      ) : (
        <p className="muted">No diff available</p>
      )}
    </DisclosureRow>
  );
}

/** The changed files, marks of what's been read, and comments held for one review. */
export function PullCode({
  projectId,
  number,
  review,
  headBranch,
  head,
  expected,
  shared,
  onReviewed,
  onStale,
}: {
  projectId: string;
  number: number;
  /** The pull request's head branch, to prefer a matching worktree when opening a file. */
  headBranch?: string;
  review?: ReviewRevision;
  head?: string;
  expected?: number | null;
  /** The page already reads the changed files; the tab shows that read, not its own. */
  shared?: ReturnType<typeof useAsync<PullFile[]>> | ReturnType<typeof useFileList>;
  onStale?(): void;
  onReviewed(): void;
}) {
  const [revision, setRevision] = useState("");
  const changed = pullChanged(projectId, number);
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const detail = useContext(PullHost);
  const canReview = allows(detail, "review");
  const currentHead = reviewHead(detail);
  const localState = useSubmissionState();
  const state = review?.drafts?.codeState ?? localState;
  const [draftHead, setDraftHead] = state.head;
  const [uncertain, setUncertain] = state.incomplete;
  const stale = !!draftHead && draftHead !== currentHead;
  const revisions = useAsync(`pull-revisions:${projectId}${repoPart(repoId)}:${number}`, (signal) => api.revisions(projectId, number, signal), { refreshOn: changed });
  const readFiles = useFileReader(projectId, number, head, currentHead);
  const own = useFileList(`pull-files:${projectId}${repoPart(repoId)}:${number}:${revision ? "commit:" + revision : currentHead || head || ""}`, (signal, how) =>
    revision ? api.commitFiles(projectId, revision, signal) : shared ? Promise.resolve([]) : readFiles(signal, how),
    { refreshOn: revision ? undefined : changed, fresh: true },
  );
  const files = revision || !shared ? own : shared;
  const localLines = useState<ReviewLineComment[]>([]);
  const localSummary = useState("");
  const [drafts, setDrafts] = review?.drafts?.lines ?? localLines;
  const [body, setBody] = review?.drafts?.summary ?? localSummary;
  const [unconfirmed, setUnconfirmed] = useState(false);
  const [find, setFind] = useState("");
  const [openByKey, setOpenByKey] = useState<Record<string, boolean>>({});
  const root = useRef<HTMLDivElement>(null);
  const revisionRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const handleRetry = useFilesRetryFocus({ files, revision, rootRef: root, revisionRef, retryRef, onStale });
  const revisionHintId = useId();
  const [layout, setLayout] = useState<"unified" | "split">("unified");
  const [busy, setBusy] = state.busy;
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
  const revisionOptions: NativeSelectOption[] | null = revisions.data && revisions.data.length > 1
    ? [
        { value: "", label: "All changes" },
        ...revisions.data.map((commit, at) => ({
          value: commit.sha,
          label: `${at + 1}. ${commit.message}`,
          suffix: ` (${commit.sha.slice(0, 7)})`,
        })),
      ]
    : null;
  const selectedRevision = revisionOptions?.find((option) => option.value === revision);
  const selectedRevisionLabel = selectedRevision ? `${selectedRevision.label}${selectedRevision.suffix ?? ""}` : "All changes";
  const revisionSelect = revisionOptions ? (
    <div className="pull-revision">
      <NativeSelect
        triggerRef={revisionRef}
        ariaLabel="Revision"
        aria-describedby={revisionHintId}
        title={selectedRevisionLabel}
        value={revision}
        options={revisionOptions}
        onChange={setRevision}
      />
      <span id={revisionHintId} className="sr-only">
        Selected revision: {selectedRevisionLabel}
      </span>
    </div>
  ) : null;
  if (files.status !== "ready") {
    return (
      <div className="pull-files" ref={root}>
        {revisionSelect}
        {files.status === "loading" ? (
          <Loading label="Loading files" rows={4} />
        ) : (
          <ErrorState compact title="Couldn't load the files" failure={files.error} retryRef={retryRef} onRetry={handleRetry} />
        )}
      </div>
    );
  }
  const scoped = scopedHost(detail);
  const canMark = !scoped || (!!currentHead && files.data.every((file) => !!file.viewed_scope));
  const viewed = files.data.filter((file) => file.viewed).length;
  const query = find.trim().toLowerCase();
  const shown = query ? files.data.filter((file) => file.path.toLowerCase().includes(query)) : files.data;
  const partial = expected != null && expected !== files.data.length;
  const nextFile = shown.findIndex((file) => !file.viewed);
  const rowKeyFor = (path: string) => (currentHead ? `${currentHead}:${path}` : path);
  const jump = () => {
    const target = shown[nextFile];
    if (!target) return;
    const key = rowKeyFor(target.path);
    setOpenByKey((prev) => (prev[key] ? prev : { ...prev, [key]: true }));
    const section = root.current?.querySelectorAll<HTMLElement>(":scope > .native-disclosure")[nextFile];
    const trigger = section?.querySelector<HTMLButtonElement>(".native-disclosure-trigger");
    trigger?.focus({ preventScroll: true });
    trigger?.scrollIntoView?.({ block: "start" });
  };
  const names = files.data.map((file) => file.path);
  const sentence = names.length < 2 ? (names[0] ?? "") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
  const mark = (file: PullFile, next: boolean) => {
    if (scoped && (!currentHead || !file.viewed_scope)) return;
    const write = scoped && currentHead && file.viewed_scope
      ? api.setViewed(projectId, number, [file.path], next, undefined, { expected_head: currentHead, viewed_scope: file.viewed_scope })
      : api.setViewed(projectId, number, [file.path], next);
    write.then(
      () => files.reload(),
      (failure: unknown) => {
        const problem = toFailure(failure);
        pushToast(`Couldn't mark that. ${problem.message}`);
        if (problem.code === "pull_head_changed") onStale?.();
        void files.reload();
      },
    );
  };
  const openFile = async (path: string, line: number | null = null) => {
    const route = parseRoute(window.location.hash);
    const activeThread = route.name === "thread" ? useWorkspace.getState().threads[route.id] : undefined;
    const normPath = (value: string) => value.replaceAll("\\", "/").replace(/\/+$/, "");
    const activeCwd = activeThread?.project_id === projectId && activeThread.cwd ? normPath(activeThread.cwd) : null;
    try {
      const { worktrees } = await pullsApi.projectWorktrees(projectId, scopedRepo);
      const chosen =
        (activeCwd ? worktrees.find((entry) => normPath(entry.path) === activeCwd) : undefined) ??
        (headBranch ? worktrees.find((entry) => entry.branch === headBranch) : undefined) ??
        worktrees.find((entry) => entry.is_main) ??
        worktrees[0];
      if (!chosen) {
        pushToast("Couldn't open the file. No worktree found.");
        return;
      }
      await openCodeLocation({
        project_id: projectId,
        worktreeId: chosen.id,
        worktreePath: chosen.path,
        path,
        line,
        column: null,
        switch_to_ide: true,
        ...(scopedRepo ? { repoId: scopedRepo } : {}),
      });
    } catch (failure) {
      pushToast(`Couldn't open the file. ${toFailure(failure).message}`);
    }
  };
  const missing = revision ? [] : drafts.filter((draft) => {
    const patch = files.data.find((file) => file.path === draft.path)?.patch;
    return !patch || !unifiedPatch(patch).some((row) => row.newNo === draft.line);
  });
  const reviewedHead = matchedReviewHead(detail, review?.head);
  const blocked = busy || !reviewedHead || Boolean(revision) || missing.length > 0;
  const discard = () => {
    setDrafts([]);
    setBody("");
    setDraftHead(undefined);
    setUncertain(false);
    setUnconfirmed(false);
  };
  const submit = async (event: string) => {
    if (event === "request_changes" && !canRequestChanges(detail)) return;
    if (stale || uncertain || !canReview || blocked || !review || !reviewedHead) return;
    setBusy(true);
    try {
      await api.review(projectId, number, event, body, drafts, undefined, reviewedHead);
      discard();
      pushToast("Review submitted");
      onReviewed();
    } catch (failure) {
      // Several host requests can make up one review. Never replay a partially delivered batch.
      const problem = toFailure(failure);
      if (problem.code === "review_incomplete" || (draftHead && (problem.code === "pull_head_changed"
        || !problem.status || problem.status === 408 || problem.status >= 500))) setUncertain(true);
      setUnconfirmed(true);
      if (review.reject(failure)) return;
      pushToast(`Couldn't submit the review. ${toFailure(failure).message}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="pull-files" ref={root}>
      {revisionSelect}
      <div className="pull-filter">
        <label className="pull-filter-field">
          <Search size={14} aria-hidden />
          <input aria-label="Filter files" placeholder="Filter files" value={find} onChange={(event) => setFind(event.target.value)} />
        </label>
        <Segmented<"unified" | "split">
          label="Diff layout"
          value={layout}
          options={[
            { value: "unified", label: "Unified" },
            { value: "split", label: "Split" },
          ]}
          onChange={setLayout}
        />
        {revision ? (
          <p className="pull-filter-count" role="status">
            {files.data.length === 1 ? "1 file in this commit" : `${files.data.length} files in this commit`}
          </p>
        ) : (
          <p className="pull-filter-count" role="status">
            {query ? `${shown.length} of ${files.data.length} files` : partial || !canMark ? `${files.data.length} files loaded` : `${viewed} of ${files.data.length} files viewed`}
            {canMark && !partial && files.data.length > 0 ? <progress aria-label="Review progress" value={viewed} max={files.data.length} /> : null}
          </p>
        )}
        {!revision && !partial && canMark && files.data.length > 0 && nextFile >= 0 ? (
          <Button small tone="primary" onClick={jump}>{viewed ? "Continue review" : "Start review"}</Button>
        ) : null}
      </div>
      {!revision && (partial || files.data.length === 0 || (canMark && (nextFile < 0 || query))) ? (
        <div className="pull-resume">
          {partial ? (
            <>
              <span role="alert">File list incomplete. Loaded {files.data.length} of {expected} files. Review progress is unavailable.</span>
              <Button small onClick={() => void files.reloadNow()}>Retry</Button>
            </>
          ) : files.data.length === 0 ? (
            <span>No changed files</span>
          ) : nextFile >= 0 ? (
            <span>{viewed} of {files.data.length} files viewed</span>
          ) : viewed === files.data.length ? (
            <span>All files viewed</span>
          ) : (
            <>
              <span>The filter “{find.trim()}” hides the remaining files.</span>
              <Button small onClick={() => setFind("")}>Show remaining files</Button>
            </>
          )}
        </div>
      ) : null}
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
        const key = rowKeyFor(file.path);
        const isOpen = openByKey[key] ?? (files.data.length <= 5 && !file.viewed);
        return (
          <FileRow
            key={key}
            file={file}
            open={isOpen}
            onOpenChange={(next) => setOpenByKey((prev) => ({ ...prev, [key]: next }))}
            layout={layout}
            drafts={stale || uncertain ? [] : drafts.filter((draft) => draft.path === file.path)}
            readOnly={revision !== "" || !canReview || stale || uncertain || busy}
            openDisabledReason={openDisabledReason}
            onOpen={(targetLine) => void openFile(file.path, targetLine ?? null)}
            onViewed={canMark ? (next) => mark(file, next) : undefined}
            onDraft={(comment) => {
              const rest = drafts.filter((draft) => !(draft.path === comment.path && draft.line === comment.line));
              const next = comment.body === null ? rest : [...rest, comment as ReviewLineComment];
              setDraftHead(next.length ? draftHead ?? currentHead : undefined);
              setDrafts(next);
            }}
          />
        );
      })}
      {drafts.length > 0 ? (
        <section className="pull-section" aria-label="Review">
          <h3>
            Review, {drafts.length} {drafts.length === 1 ? "comment" : "comments"}
          </h3>
          {stale || uncertain || !canReview ? (
            <>
              <ProviderNotice message={uncertain
                ? "Some comments may already be on the host. Check the discussion before starting a new review."
                : "The pull request changed. Review the latest changes before starting a new review."} />
              {drafts.map((draft) => <p key={draft.path + ":" + draft.line}>{draft.path}:{draft.line} · {draft.body}</p>)}
              {body ? <p>{body}</p> : null}
              <Button small disabled={busy} onClick={discard}>Discard local review</Button>
            </>
          ) : <>
            {unconfirmed ? <p role="alert">Check the conversation before retrying. Some comments may already be posted.</p> : null}
            {revision ? <p>Choose All changes to submit your review.</p> : null}
            {missing.map((draft) => (
              <div key={JSON.stringify([draft.path, draft.line])}>
                <p role="alert">{draft.path}:{draft.line} is no longer in the diff. Copy your note to a current line before removing it.</p>
                <p>{draft.body}</p>
                <Button small onClick={() => setDrafts(drafts.filter((item) => item !== draft))}>Remove outdated note</Button>
              </div>
            ))}
            <textarea disabled={busy} aria-label="Review summary" placeholder="Summary" rows={2} value={body} onChange={(event) => setBody(event.target.value)} />
            <div className="pull-form-actions">
              <Button small disabled={blocked} onClick={() => void submit("comment")}>
                Submit comments
              </Button>
              <Button small disabled={blocked} onClick={() => void submit("approve")}>
                Approve
              </Button>
              {canRequestChanges(detail) && <Button small disabled={blocked} onClick={() => void submit("request_changes")}>
                Request changes
              </Button>}
            </div>
          </>}
        </section>
      ) : null}
    </div>
  );
}
