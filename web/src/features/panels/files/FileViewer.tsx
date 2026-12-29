import { AppWindow, Code2, Copy, Download, ExternalLink, Paperclip } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { openThreadFileInBrowser, readThreadFile } from "../api";
import type { FileContent } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { openCodeLocation } from "../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../product/state/ui";
import { useFileTabRefresh } from "../../../product/state/fileTabRefresh";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { chipId, fileExcerpt, languageForPath } from "../../../product/composer/composerContext";
import { Button, IconButton } from "../../../ui/controls";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { DocumentViewer, FileBytes, FileMedia, FilePreview, ZipViewer, isZipPath, officeKind, previewKind } from "../../../product/filePreview";
import { mediaKind, rawUrl } from "../../../product/media/media";
import { Markdown, Mermaid } from "../../content";
import { matchingThreadWorktreeId, openInEditor, resolveSecondaryWorktreePath } from "./openInEditor";
import { TrustOffer } from "../../repos";
import { useWorkspace } from "../../../product/state/workspace";
import { FileComments } from "./FileComments";
import { formatBytes } from "../../../lib/format";
import { BinaryFile, LargeFile, OpenedInFull } from "./viewer/FileGuards";
import { ReviewableCodeView } from "./viewer/ReviewableCodeView";
import { FileLoading } from "./viewer/ReadOnlyCodeView";

/** Reads a rich previewable file (Markdown, Mermaid, CSV, SVG, HTML) with Preview and read-only Source modes. */
export function FileBody({
  threadId,
  path,
  file,
  line,
  cwd,
  repoId,
  repoName,
  onModeChange,
}: {
  threadId: string;
  path: string;
  file: FileContent;
  line: number | null;
  cwd: string;
  /** Another repository of the thread whose worktree holds `path`: line comments carry it. */
  repoId?: string;
  /** That repository's name, so a line comment says where the file is. */
  repoName?: string;
  onModeChange?(mode: "preview" | "source"): void;
}) {
  const kind = previewKind(path);
  const [mode, setMode] = useState<"preview" | "source">(kind && !line ? "preview" : "source");
  useEffect(() => {
    onModeChange?.(mode);
  }, [mode, onModeChange]);
  return (
    <>
      <div className="file-modes segment" role="radiogroup" aria-label="View">
        {kind ? (
          <button type="button" role="radio" aria-checked={mode === "preview"} onClick={() => setMode("preview")}>
            Preview
          </button>
        ) : null}
        <button type="button" role="radio" aria-checked={mode === "source"} onClick={() => setMode("source")}>
          Source
        </button>
      </div>
      {mode === "preview" && kind ? (
        <FilePreview
          kind={kind}
          text={file.content}
          {...(repoId === undefined ? {} : { repoId })}
          renderMarkdown={(md, rId) => <Markdown text={md} {...(rId === undefined ? {} : { repoId: rId })} />}
          renderMermaid={(code) => <Mermaid code={code} />}
        />
      ) : null}
      {mode === "source" ? (
        <FileComments
          key={`${threadId}:${cwd}:${path}:${file.revision}:${repoId ?? ""}`}
          threadId={threadId}
          cwd={cwd}
          path={path}
          revision={file.revision}
          repoId={repoId}
          repoName={repoName}
          text={file.content}
          revealedLine={line}
        />
      ) : null}
    </>
  );
}

/** A read-only viewer for a file of the thread's checkout, or of a repository it holds, with Edit in Code handoff. */
export function Viewer({
  threadId,
  path,
  line,
  repoId,
  repoName,
  repoFolder,
  primaryRepo,
  previewRepoId,
  locked: worktreeLocked = false,
  onBack,
}: {
  threadId: string;
  tabId?: string;
  path: string;
  line: number | null;
  repoId?: string;
  repoName?: string;
  repoFolder?: string;
  primaryRepo?: boolean;
  previewRepoId?: string;
  locked?: boolean;
  onBack?(): void;
}) {
  const thread = useWorkspace((state) => state.threads[threadId]);
  const cwd = thread?.cwd ?? "";
  const projectId = thread?.project_id ?? "";
  const foreign = repoId !== undefined;
  const media = mediaKind(path);
  const zip = isZipPath(path);
  const office = officeKind(path);
  const fileOpVersion = useFileTabRefresh(path, { projectId, cwd, repoId, repoFolder });
  const readKey = `file:${JSON.stringify(foreign ? [threadId, cwd, path, repoId] : [threadId, cwd, media ? "" : path])}:${fileOpVersion}`;
  const read = useAsync(readKey, async (signal) => {
    const content = media && !foreign ? null : await readThreadFile(threadId, path, signal, repoId);
    if ((useWorkspace.getState().threads[threadId]?.cwd ?? "") !== cwd) throw new DOMException("Checkout changed", "AbortError");
    return { cwd, path, content };
  });
  const [opened, setOpened] = useState<{ key: string; whole: FileContent } | null>(null);
  const whole = opened?.key === readKey ? opened.whole : null;
  const [selectedLine, setSelectedLine] = useState<number | null>(line);
  const [bodyMode, setBodyMode] = useState<"preview" | "source">(previewKind(path) && !line ? "preview" : "source");
  useEffect(() => {
    setSelectedLine(line);
    setBodyMode(previewKind(path) && !line ? "preview" : "source");
  }, [path, line, readKey]);
  useEffect(
    () => () => {
      setOpened(null);
    },
    [readKey],
  );
  const file = { ...read, data: read.data?.cwd === cwd && read.data.path === path ? (whole ?? read.data.content) : null };
  const canEditInCode =
    !media &&
    !zip &&
    !office &&
    !file.data?.binary &&
    Boolean(projectId && !thread?.project_removed && !thread?.scratch && cwd.trim());
  const pushToast = useUi((state) => state.pushToast);
  const [copying, setCopying] = useState(false);
  const copyable = file.data && !file.data.binary && !file.data.truncated ? file.data.content : null;
  const attachable = copyable !== null && (repoId !== undefined || primaryRepo === true ? repoName !== undefined : true);
  const copyContents = async () => {
    if (copyable === null) return;
    const clipboard = navigator.clipboard;
    if (!clipboard) {
      pushToast("Couldn't copy. The clipboard is unavailable.");
      return;
    }
    setCopying(true);
    try {
      await clipboard.writeText(copyable);
      pushToast("Contents copied");
    } catch (failure) {
      const reason = failure instanceof Error && failure.message ? failure.message : "The clipboard is unavailable.";
      pushToast(`Couldn't copy. ${reason}`);
    } finally {
      setCopying(false);
    }
  };
  const openExternal = () => openInEditor(threadId, path, selectedLine ?? line, repoId);
  const openInCode = async (targetLine: number | null = selectedLine ?? line) => {
    if (!canEditInCode) {
      pushToast("Couldn't open this checkout in Code.");
      return;
    }
    try {
      const worktreePath = await resolveSecondaryWorktreePath(threadId, cwd, repoId, repoFolder ?? repoName);
      if (repoId !== undefined && !worktreePath) {
        pushToast("Couldn't open this checkout in Code.");
        return;
      }
      const worktreeId = worktreePath ? matchingThreadWorktreeId(projectId, threadId, worktreePath, repoId) : undefined;
      await openCodeLocation({
        project_id: projectId,
        path,
        line: targetLine,
        column: null,
        switch_to_ide: true,
        ...(worktreeId ? { worktreeId } : {}),
        ...(worktreePath ? { worktreePath } : {}),
        ...(repoId === undefined ? {} : { repoId }),
      });
    } catch {
      pushToast("Couldn't open this checkout in Code.");
    }
  };
  const preview = !media && !zip && !office && previewKind(path) !== null;
  const plain = !media && !zip && !office && !preview;
  const large = !media && !zip && !office && !!file.data?.truncated;
  const binaryPlain = plain && !!file.data && file.data.binary;
  const viewingCode = plain && !!file.data && !file.data.binary && !file.data.truncated;
  const bar = file.status !== "error" && !large && !binaryPlain && !(plain && file.status === "loading");
  const previewOwner = useRef<symbol | null>(null);
  useLayoutEffect(() => () => { previewOwner.current = null; }, [readKey, previewRepoId]);
  const openInBrowser = async () => {
    const request = Symbol();
    previewOwner.current = request;
    const current = () => previewOwner.current === request && useUi.getState().layoutKey === threadId;
    try {
      await openThreadFileInBrowser(threadId, path, repoId ?? previewRepoId);
      if (current()) useUi.getState().showInBrowser("");
    } catch (failure) {
      if (current()) pushToast(`Couldn't open it. ${toFailure(failure).message}`);
    }
  };
  return (
    <div className="files-viewer" data-thread-id={threadId} data-read-only="true" data-editor={viewingCode || large || binaryPlain || undefined}>
      {bar ? (
        <div className="panel-bar">
          {onBack ? (
            <Button small tone="quiet" onClick={onBack}>
              Files
            </Button>
          ) : null}
          <div className="artifact-scope">
            <code title={path}>{path}</code>
            <small>{[repoName, worktreeLocked || file.data?.read_only || media || zip || office || plain || bodyMode === "source" ? "View only" : "Preview"].filter(Boolean).join(" · ")}</small>
          </div>
          {file.data && (zip || office) ? <span className="zip-size">{formatBytes(file.data.size)}</span> : null}
          <IconButton label="Copy contents" disabled={copyable === null || copying} onClick={() => void copyContents()}>
            <Copy size={14} aria-hidden />
          </IconButton>
          <IconButton
            label="Add file to message"
            disabled={!attachable}
            onClick={() => {
              useComposerChips.getState().add(threadId, {
                id: chipId(),
                kind: "file",
                path,
                line: selectedLine ?? line,
                excerpt: copyable === null ? null : fileExcerpt(copyable, selectedLine ?? line),
                language: languageForPath(path),
                ...(repoId === undefined ? {} : { repoId }),
                ...(repoName === undefined ? {} : { repoName }),
              });
              pushToast("File added to your message");
            }}
          >
            <Paperclip size={14} aria-hidden />
          </IconButton>
          <a className="icon-btn" aria-label="Save file" title="Save file" href={rawUrl(threadId, path, true, repoId)} download onClick={() => pushToast("Download started")}>
            <Download size={14} aria-hidden />
          </a>
          {/\.x?html?$/i.test(path) ? (
            <IconButton label="Open in browser" onClick={() => void openInBrowser()}>
              <AppWindow size={14} aria-hidden />
            </IconButton>
          ) : null}
          {canEditInCode ? (
            <Button small tone="quiet" onClick={() => void openInCode()}>
              <Code2 size={13} aria-hidden />
              Edit in Code
            </Button>
          ) : null}
          <IconButton label="Open in External Editor" onClick={() => void openExternal()}>
            <ExternalLink size={14} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      {foreign && file.status === "error" && file.error.status === 409 && file.error.code === "repo_untrusted" ? (
        <div className="ed-banner" data-tone="error" role="alert">
          <div>
            <TrustOffer threadId={threadId} repoId={repoId} message={file.error.message} onDone={file.reload} />
          </div>
        </div>
      ) : file.status === "error" && file.error.status === 404 ? (
        <Empty title={foreign ? "This file isn't in this repository." : "This file isn't in this checkout."} />
      ) : file.status === "error" ? (
        <ErrorState compact title="Couldn't read this file" failure={file.error} onRetry={file.reload} />
      ) : media ? (
        foreign && file.status === "loading" ? (
          <Loading label="Loading file" rows={6} />
        ) : (
          <FileMedia kind={media} threadId={threadId} path={path} repoId={repoId} />
        )
      ) : file.status === "loading" ? (
        plain ? <FileLoading path={path} /> : <Loading label="Loading file" rows={6} />
      ) : !file.data ? null : zip ? (
        <ZipViewer
          threadId={threadId}
          path={path}
          size={file.data.size}
          repoId={repoId}
          renderMarkdown={(md, rId) => <Markdown text={md} {...(rId === undefined ? {} : { repoId: rId })} />}
          renderMermaid={(code) => <Mermaid code={code} />}
        />
      ) : office ? (
        <DocumentViewer threadId={threadId} path={path} kind={office} size={file.data.size} repoId={repoId} />
      ) : binaryPlain ? (
        <BinaryFile threadId={threadId} path={path} size={Number(file.data.size)} repoId={repoId} />
      ) : file.data.binary ? (
        <FileBytes threadId={threadId} path={path} size={file.data.size} as="hex" repoId={repoId} />
      ) : large ? (
        <LargeFile threadId={threadId} path={path} file={file.data} repoId={repoId} onOpened={(next) => setOpened({ key: readKey, whole: next })} />
      ) : viewingCode ? (
        <ReviewableCodeView
          key={JSON.stringify([threadId, cwd, repoId, path, file.data.revision])}
          target={attachable ? { threadId, cwd, path, revision: file.data.revision, repoId, repoName } : undefined}
          path={path}
          text={file.data.content}
          reveal={line}
          hideHeader
          banner={whole ? <OpenedInFull size={whole.size} /> : undefined}
          onLineSelect={setSelectedLine}
        />
      ) : (
        <>
          {whole ? <OpenedInFull size={whole.size} /> : null}
          <FileBody
            threadId={threadId}
            cwd={cwd}
            path={path}
            file={file.data}
            line={line}
            onModeChange={setBodyMode}
            {...(repoId === undefined ? {} : { repoId })}
            {...(repoName === undefined ? {} : { repoName })}
          />
        </>
      )}
    </div>
  );
}
