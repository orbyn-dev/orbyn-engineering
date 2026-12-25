import { AppWindow, Code2, Copy, Download, ExternalLink, Paperclip } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type MutableRefObject } from "react";
import { openThreadFileInBrowser, readThreadFile, saveThreadFile } from "../api";
import type { FileContent } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { clearStagedBuffer, registerDirtyBuffer, stageBufferHandoff, unregisterDirtyBuffer } from "../../../product/state/navigation/codeBufferBridge";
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
import { BinaryFile } from "../editor/BinaryFile";
import { EditorLoading } from "../editor/EditorShell";
import { FileEditor } from "../editor/FileEditor";
import { LargeFile, OpenedInFull } from "../editor/LargeFile";
import { useEditorSessions } from "../editor/editorSessions";


interface FileBodyDraftHandle {
  dirty: boolean;
  text: string;
  saved: string;
  revision: string | null;
  clear(): void;
}

/** Reads a file by what it holds, with the source a click away and edits saved safely. Exported for direct draft-state testing. */
export function FileBody({
  threadId,
  path,
  file,
  line,
  cwd,
  repoId,
  repoName,
  repoFolder,
  onSaved,
  readOnly = false,
  draftRef,
}: {
  threadId: string;
  path: string;
  file: FileContent;
  line: number | null;
  cwd: string;
  /** Another repository of the thread whose worktree holds `path`: the save and the line comments carry it. */
  repoId?: string;
  /** That repository's name, so a line comment says where the file is. */
  repoName?: string;
  /** Unsanitized folder name for secondary repo checkout path matching. */
  repoFolder?: string;
  onSaved(): void;
  /** The service says the file cannot be written: Preview and Source stay, Edit and Save go. */
  readOnly?: boolean;
  draftRef?: MutableRefObject<FileBodyDraftHandle | null>;
}) {
  const kind = previewKind(path);
  const [mode, setMode] = useState<"preview" | "source" | "edit">(kind && !line ? "preview" : "source");
  // Unsaved edits keep their own text and base revision across newer reads; a clean viewer derives straight from `file`
  // (or from the just-saved snapshot until `onSaved()` delivers the refreshed `file`).
  const [draft, setDraft] = useState<{ text: string; baseContent: string; baseRevision: string | null } | null>(null);
  const [savedSnapshot, setSavedSnapshot] = useState<{
    content: string;
    revision: string | null;
    fromContent: string;
    fromRevision: string | null;
  } | null>(null);
  const activeSaved =
    savedSnapshot !== null &&
    savedSnapshot.fromContent === file.content &&
    savedSnapshot.fromRevision === file.revision
      ? savedSnapshot
      : null;
  useEffect(() => {
    if (savedSnapshot !== null && activeSaved === null) setSavedSnapshot(null);
  }, [savedSnapshot, activeSaved]);
  const base = draft
    ? { content: draft.baseContent, revision: draft.baseRevision }
    : activeSaved
      ? { content: activeSaved.content, revision: activeSaved.revision }
      : { content: file.content, revision: file.revision };
  const text = draft ? draft.text : base.content;
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const modified = text !== base.content;
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? "");
  const updateText = (next: string) => {
    if (next === base.content && base.content === file.content && base.revision === file.revision) {
      setDraft(null);
      return;
    }
    setDraft({ text: next, baseContent: base.content, baseRevision: base.revision });
  };
  const save = async (): Promise<boolean> => {
    setSaving(true);
    setError(null);
    try {
      const saved = await saveThreadFile(threadId, { path, content: text, base_revision: base.revision, ...(repoId === undefined ? {} : { repo_id: repoId }) });
      setSavedSnapshot({
        content: text,
        revision: saved.revision,
        fromContent: file.content,
        fromRevision: file.revision,
      });
      setDraft(null);
      setMode(kind ? "preview" : "source");
      onSaved();
      return true;
    } catch (failure) {
      const known = toFailure(failure);
      setError(known.status === 409 ? "This file changed on disk. Reload it before saving." : `Couldn't save. ${known.message}`);
      return false;
    } finally {
      setSaving(false);
    }
  };
  const saveRef = useRef(save);
  saveRef.current = save;
  const clearDraft = () => {
    setDraft(null);
    setError(null);
  };
  useLayoutEffect(() => {
    if (!draftRef) return;
    draftRef.current = {
      dirty: modified,
      text,
      saved: base.content,
      revision: base.revision,
      clear: clearDraft,
    };
  });
  const bridgeId = `file-viewer:${JSON.stringify([threadId, cwd, path, repoId ?? ""])}`;
  useEffect(() => {
    if (!modified && !saving) {
      unregisterDirtyBuffer(bridgeId);
      return;
    }
    const worktreePath =
      repoId && (repoFolder ?? repoName) && cwd
        ? `${cwd.replace(/[\\/]+$/, "")}/${repoFolder ?? repoName}`
        : cwd;
    const worktreeId =
      projectId && worktreePath
        ? matchingThreadWorktreeId(projectId, threadId, worktreePath, repoId)
        : undefined;
    registerDirtyBuffer({
      id: bridgeId,
      source: "file-viewer",
      projectId,
      repoId,
      ...(worktreeId ? { worktreeId } : {}),
      worktreePath,
      path,
      text,
      saved: base.content,
      revision: base.revision,
      saving,
      save: () => saveRef.current(),
      discard: () => {
        setDraft(null);
        setError(null);
      },
      restore: (snapshot) => {
        setDraft({
          text: snapshot.text,
          baseContent: snapshot.saved,
          baseRevision: snapshot.revision ?? "",
        });
      },
    });
  }, [bridgeId, modified, saving, projectId, threadId, repoId, repoFolder, repoName, cwd, path, text, base.content, base.revision]);
  useEffect(() => () => {
    unregisterDirtyBuffer(bridgeId);
    if (draftRef) draftRef.current = null;
  }, [bridgeId, draftRef]);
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
        {readOnly ? null : (
          <button type="button" role="radio" aria-checked={mode === "edit"} onClick={() => setMode("edit")}>
            Edit
          </button>
        )}
      </div>
      {modified && <span role="status" className="file-draft-note">Unsaved changes{mode === "source" ? " · Showing saved source" : ""}</span>}
      {mode === "preview" && kind ? (
        <FilePreview
          kind={kind}
          text={modified ? text : file.content}
          {...(repoId === undefined ? {} : { repoId })}
          renderMarkdown={(md, rId) => <Markdown text={md} {...(rId === undefined ? {} : { repoId: rId })} />}
          renderMermaid={(code) => <Mermaid code={code} />}
        />
      ) : null}
      {mode === "source" ? <FileComments key={`${threadId}:${cwd}:${path}:${file.revision}:${repoId ?? ""}`} threadId={threadId} cwd={cwd}
        path={path} revision={file.revision} repoId={repoId} repoName={repoName} text={file.content} revealedLine={line} /> : null}
      {mode === "edit" && !readOnly ? (
        <div className="file-editor">
          <textarea aria-label={`Edit ${path}`} readOnly={saving} value={text} spellCheck={false} onChange={(event) => updateText(event.target.value)} />
          {error ? (
            <p className="field-error" role="alert">
              {error}
            </p>
          ) : null}
          <Button small disabled={saving || text === file.content} onClick={() => void save()}>
            Save
          </Button>
        </div>
      ) : null}
    </>
  );
}

/** A file of the thread's checkout, or of a repository it holds, by what it holds. Exported so the bar's own controls can be tested from one file. */
export function Viewer({ threadId, tabId, path, line, repoId, repoName, repoFolder, primaryRepo, previewRepoId, locked: worktreeLocked = false, onBack }: { threadId: string; tabId: string; path: string; line: number | null; /** Another repository of a multi-repository thread: `path` is relative to it, and every read and write carries its `repo_id`. Absent is the thread's own checkout, as always. */ repoId?: string; /** The repository's name, so its chip and its line comments say where the file is. */ repoName?: string; /** Unsanitized folder name for secondary repository checkout paths. */ repoFolder?: string; /** The tab names the thread's primary repository of a multi-repository thread. */ primaryRepo?: boolean; /** Browser previews need the primary id because their absent-id path is relative to the task folder. */ previewRepoId?: string; /** The thread's own worktree is locked: its files read and are never saved. */ locked?: boolean; onBack?(): void }) {
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd ?? "");
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? "");
  const draftRef = useRef<FileBodyDraftHandle | null>(null);
  // Every preview reads the raw route, which takes the repository: another repository's image, PDF, media, archive
  // and document load from its own worktree. The outside editor (`open-in-editor`) and the browser preview
  // (`previews/file`) take it too, so a foreign tab offers both; its line comment and its file chip name the repository.
  // Primary file reads send no `repo_id`; browser previews instead need the explicit id because their default is the task folder.
  const foreign = repoId !== undefined;
  const media = mediaKind(path);
  // An archive is read as a folder list rather than as bytes, so it never
  // reaches the hex view even though the service calls the file binary.
  const zip = isZipPath(path);
  // A Word document is read the same way: its own bytes, through the worker.
  const office = officeKind(path);
  // A person's file action in the explorer changed this path: read it again, so a deleted file says it is gone.
  const fileOpVersion = useFileTabRefresh(path);
  const readKey = `file:${JSON.stringify(foreign ? [threadId, cwd, path, repoId] : [threadId, cwd, media ? "" : path])}:${fileOpVersion}`;
  const read = useAsync(readKey, async (signal) => {
    // A media element asks for its own bytes: the thread's own checkout skips the read as it always has, while another
    // repository's file reads it only to hear a refusal (an untrusted or missing repository) before an element fails to load.
    const content = media && !foreign ? null : await readThreadFile(threadId, path, signal, repoId);
    if ((useWorkspace.getState().threads[threadId]?.cwd ?? "") !== cwd) throw new DOMException("Checkout changed", "AbortError");
    return { cwd, path, content };
  });
  // Key changes are cleared by an effect; never expose old bytes in that render.
  // editor-large: a file over the plain read's cap that the person asked to open in full, until this read's key changes.
  const [opened, setOpened] = useState<{ key: string; whole: FileContent } | null>(null);
  const whole = opened?.key === readKey ? opened.whole : null;
  // After a save the plain read would be cut at the cap again: a file opened in full is read in full, revision included.
  const [stale, setStale] = useState<string | null>(null);
  // A full re-read belongs to the file it was asked for: leaving it (or asking again) makes the answer of an older one worthless.
  const ticket = useRef(0);
  useEffect(
    () => () => {
      // Leaving this file forgets what was opened in full, so a return to it shows a fresh ordinary read, not the old answer.
      ticket.current += 1;
      setOpened(null);
      setStale(null);
    },
    [readKey],
  );
  const reloadWhole = async () => {
    const mine = (ticket.current += 1);
    try {
      const fresh = await readThreadFile(threadId, path, undefined, repoId, true);
      if (ticket.current !== mine) return;
      setOpened({ key: readKey, whole: fresh });
      setStale(null);
    } catch (failure) {
      if (ticket.current === mine) setStale(toFailure(failure).message);
    }
  };
  const file = { ...read, data: read.data?.cwd === cwd && read.data.path === path ? (whole ?? read.data.content) : null };
  const pushToast = useUi((state) => state.pushToast);
  const [copying, setCopying] = useState(false);
  // Only a complete, non-binary file has text to copy: a media file is never
  // read here, and a truncated one is not all there is.
  const copyable = file.data && !file.data.binary && !file.data.truncated ? file.data.content : null;
  // A repository's file chip names its repository, so it waits for the panel to have read that name: a path alone would read
  // as the thread's own checkout's file of the same path. The primary repository's chip carries the name only.
  const attachable = copyable !== null && ((repoId !== undefined || primaryRepo === true) ? repoName !== undefined : true);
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
  const openExternal = () => openInEditor(threadId, path, line, repoId);
  const openInCode = async () => {
    if (!projectId) {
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
      const draft = draftRef.current;
      let stagedIdentity: { projectId: string; repoId?: string; worktreeId?: string; worktreePath?: string; path: string } | null = null;
      if (draft?.dirty) {
        const snapshotText = draft.text;
        stagedIdentity = {
          projectId,
          ...(repoId === undefined ? {} : { repoId }),
          ...(worktreeId ? { worktreeId } : {}),
          ...(worktreePath ? { worktreePath } : {}),
          path,
        };
        stageBufferHandoff({
          ...stagedIdentity,
          text: snapshotText,
          saved: draft.saved,
          revision: draft.revision,
          onTransferred: () => {
            if (draftRef.current?.text === snapshotText) draftRef.current.clear();
          },
        });
      }
      try {
        await openCodeLocation({
          project_id: projectId,
          path,
          line,
          column: null,
          switch_to_ide: true,
          ...(worktreeId ? { worktreeId } : {}),
          ...(worktreePath ? { worktreePath } : {}),
          ...(repoId === undefined ? {} : { repoId }),
        });
      } catch (failure) {
        if (stagedIdentity) clearStagedBuffer(stagedIdentity);
        throw failure;
      }
    } catch {
      pushToast("Couldn't open this checkout in Code.");
    }
  };
  // Markdown and its siblings are drawn by what they hold, with Source and Edit beside Preview. Any other text file is the
  // editor (Engineer Designs v106), which has no bar of its own: what it offers is in the header and the tab menu. Another
  // repository's file is drawn the same way as the thread's own: this read, its save on screen, its rendered preview and its
  // line comments all carry the tab's repo_id (issue #1060).
  const preview = !media && !zip && !office && previewKind(path) !== null;
  const plain = !media && !zip && !office && !preview;
  // A file of any text kind over the plain read's cap (editor-large): a preview kind such as CSV is paused the same way.
  const large = !media && !zip && !office && !!file.data?.truncated;
  const editing = plain && !!file.data && !file.data.binary && !file.data.truncated;
  const locked = plain && !!file.data && file.data.binary;
  // Everything but an error wears the editor's own frame, a file over the plain read's cap (editor-large) included.
  const bare = (plain || large) && file.status !== "error";
  // A rendered preview keeps the bar that reads it, saves it and copies it; the editor carries its own frame, and a
  // refusal is drawn without one.
  const bar = !bare && (!foreign || (file.status !== "error" && !plain));
  const setLock = useEditorSessions((state) => state.lock);
  useEffect(() => {
    setLock(threadId, tabId, locked);
    return () => setLock(threadId, tabId, false);
  }, [threadId, tabId, locked, setLock]);
  const openInBrowser = async () => {
    try {
      await openThreadFileInBrowser(threadId, path, repoId ?? previewRepoId);
      useUi.getState().showInBrowser("");
    } catch (failure) {
      pushToast(`Couldn't open it. ${toFailure(failure).message}`);
    }
  };
  return (
    <div className="files-viewer" data-thread-id={threadId} data-editor={bare || undefined}>
      {bar ? (
      <div className="panel-bar">
        {onBack ? (
          <Button small tone="quiet" onClick={onBack}>
            Files
          </Button>
        ) : null}
        <div className="artifact-scope">
          <code title={path}>{path}</code>
          <small>{[repoName, worktreeLocked || file.data?.read_only || media || zip || office ? "View only" : "Preview"].filter(Boolean).join(" · ")}</small>
        </div>
        {file.data && (zip || office) ? <span className="zip-size">{formatBytes(file.data.size)}</span> : null}
        <IconButton label="Copy contents" disabled={copyable === null || copying} onClick={() => void copyContents()}>
          <Copy size={14} aria-hidden />
        </IconButton>
        {/* A repository's file keeps the chip its tab names, client-only, as its line comments do. */}
        <IconButton
          label="Add file to message"
          disabled={!attachable}
          onClick={() => {
            useComposerChips.getState().add(threadId, {
              id: chipId(),
              kind: "file",
              path,
              line,
              excerpt: copyable === null ? null : fileExcerpt(copyable, line),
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
        {projectId ? (
          <IconButton label="Open in Code" onClick={() => void openInCode()}>
            <Code2 size={14} aria-hidden />
          </IconButton>
        ) : null}
        <IconButton label="Open in External Editor" onClick={() => void openExternal()}>
          <ExternalLink size={14} aria-hidden />
        </IconButton>
      </div>
      ) : null}
      {foreign && file.status === "error" && file.error.status === 409 && file.error.code === "repo_untrusted" ? (
        <div className="ed-banner" data-tone="error" role="alert"><div><TrustOffer threadId={threadId} repoId={repoId} message={file.error.message} onDone={file.reload} /></div></div>
      ) : file.status === "error" && file.error.status === 404 ? (
        // A moved thread reads its files from the new checkout, which may not have this one.
        <Empty title={foreign ? "This file isn't in this repository." : "This file isn't in this checkout."} />
      ) : file.status === "error" ? (
        <ErrorState compact title="Couldn't read this file" failure={file.error} onRetry={file.reload} />
      ) : media ? (
        foreign && file.status === "loading" ? <Loading label="Loading file" rows={6} /> : <FileMedia kind={media} threadId={threadId} path={path} repoId={repoId} />
      ) : file.status === "loading" ? (
        plain ? <EditorLoading path={path} /> : <Loading label="Loading file" rows={6} />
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
      ) : file.data.binary && plain ? (
        <BinaryFile threadId={threadId} path={path} size={Number(file.data.size)} repoId={repoId} />
      ) : file.data.binary ? (
        <FileBytes threadId={threadId} path={path} size={file.data.size} as="hex" repoId={repoId} />
      ) : large ? (
        <LargeFile threadId={threadId} path={path} file={file.data} repoId={repoId} onOpened={(next) => setOpened({ key: readKey, whole: next })} />
      ) : file.data.truncated ? (
        <FileBytes threadId={threadId} path={path} size={file.data.size} as="text" repoId={repoId} />
      ) : editing ? (
        <FileEditor threadId={threadId} tabId={tabId} path={path} file={file.data} line={line} cwd={cwd} {...(repoId === undefined ? {} : { repoId })} {...(repoName === undefined ? {} : { repoName })} {...(repoFolder === undefined ? {} : { repoFolder })} locked={worktreeLocked} openedInFull={whole !== null} onReload={(fresh) => (whole === null ? file.reload() : setOpened({ key: readKey, whole: fresh }))} />
      ) : (
        <>
        {whole ? <OpenedInFull size={whole.size} /> : null}
        {stale !== null ? (
          <div className="ed-banner" data-tone="error" role="alert">
            <div><b>Could not read the whole file again.</b> {stale} What is shown may be out of date.</div>
            <div className="ed-banner-end"><Button small onClick={() => void reloadWhole()}>Try again</Button></div>
          </div>
        ) : null}
        <FileBody threadId={threadId} cwd={cwd} path={path} file={file.data} line={line} {...(repoId === undefined ? {} : { repoId })} {...(repoName === undefined ? {} : { repoName })} {...(repoFolder === undefined ? {} : { repoFolder })} onSaved={whole === null ? file.reload : () => void reloadWhole()} readOnly={worktreeLocked || file.data.read_only === true} draftRef={draftRef} />
        </>
      )}
    </div>
  );
}
