import { revealLabel } from "../revealLabel";
import { useEffect, useState } from "react";
import { ExternalLink, FolderOpen } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { UnifiedFilePreview, classifyFilePreview, previewKind } from "../../../product/filePreview";
import { rawUrl } from "../../../product/media/media";
import { projectImageCandidateUrl } from "../../../product/projects/projectImages";
import { Button } from "../../../ui/controls";
import { radioKeys } from "../../../ui/tabKeys";
import { FileTypeIcon, Markdown, Mermaid } from "../../content";
import { nameOf, type CodeSession, type Document } from "../session/codeSession";
import type { FileHandoff } from "../tools/useFileHandoff";
import { openInOutsideEditor, revealInFinder } from "./tabUtils";

export type BinaryPreviewKind = "image" | "pdf" | "video" | "audio" | "font" | "zip" | "office" | "other";

export function binaryPreviewKind(path: string): BinaryPreviewKind {
  const info = classifyFilePreview(path);
  if (info.media) return info.media;
  if (info.zip) return "zip";
  if (info.office) return "office";
  return "other";
}

interface BinaryPreviewProps {
  session: CodeSession;
  doc: Document;
  row: ExplorerWorktree;
  files?: FileHandoff;
}

/**
 * Shared binary/Office/ZIP/media preview surface for the Code IDE workbench.
 * Delegates rendering to `product/filePreview`'s `UnifiedFilePreview` so
 * Chat panels and Code tabs preview files identically.
 */
export function BinaryPreview({ session, doc, row, files }: BinaryPreviewProps) {
  const path = doc.file.path;
  const info = classifyFilePreview(path);
  const kind = binaryPreviewKind(path);
  const [imageFailed, setImageFailed] = useState(false);

  useEffect(() => {
    setImageFailed(false);
  }, [path, doc.file.revision]);

  const threadId = files?.target ?? row.threads[0]?.id ?? null;
  const repoId = session.root.repoId;
  const size = Number(doc.file.size);
  const previewUrl = threadId
    ? rawUrl(threadId, path, false, repoId)
    : info.media === "image" && row.is_main && !repoId
      ? projectImageCandidateUrl(session.root.projectId, path)
      : null;

  const sizeLabel = `${size.toLocaleString()} bytes`;
  const canOpenOutside = canSendPersonKey() && typeof session.api.openOutside === "function";

  const actions = (
    <div className="code-preview-actions">
      <Button small tone="quiet" disabled={!canOpenOutside} icon={<FolderOpen size={14} />}
        onClick={() => { void revealInFinder(session, path); }}>
        {revealLabel()}
      </Button>
      <Button small tone="quiet" disabled={!canOpenOutside} icon={<ExternalLink size={14} />}
        onClick={() => { void openInOutsideEditor(session, path, files); }}>
        Open in editor
      </Button>
    </div>
  );

  const fallback = (
    <div className="code-center code-binary-card">
      <FileTypeIcon path={path} size={28} />
      <p>Binary file · {sizeLabel}</p>
      {actions}
    </div>
  );

  const canPreview =
    !imageFailed &&
    ((info.media && previewUrl !== null) ||
      ((info.zip || info.office) && threadId !== null));

  if (!canPreview) return fallback;

  const stageClass = info.media === "image" ? "code-preview-stage" : "code-preview-body";

  return (
    <div className="code-preview" data-kind={kind}>
      <div className="code-preview-bar">
        <FileTypeIcon path={path} size={14} />
        <span className="code-preview-meta">{nameOf(path)} · {sizeLabel}</span>
        {actions}
      </div>
      <div className={stageClass}>
        <UnifiedFilePreview
          path={path}
          threadId={threadId}
          {...(repoId === undefined ? {} : { repoId })}
          size={size}
          mediaUrl={previewUrl}
          imgClassName="code-preview-img"
          frameClassName="code-preview-pdf"
          onImageError={() => setImageFailed(true)}
          binaryFallback={fallback}
          renderMarkdown={(md, rId) => <Markdown text={md} {...(rId === undefined ? {} : { repoId: rId })} />}
          renderMermaid={(code) => <Mermaid code={code} />}
        />
      </div>
    </div>
  );
}

/** Tracks which previewable text tabs are currently showing Preview instead of Code. */
export function useIdePreviewPaths() {
  const [previewPaths, setPreviewPaths] = useState<ReadonlySet<string>>(() => new Set());
  const togglePreview = (path: string) => {
    setPreviewPaths((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  };
  return { previewPaths, togglePreview };
}

/** Compact visible Code/Preview switch rendered inside BreadcrumbBar actions. */
export function IdePreviewToggle({
  doc,
  active,
  onToggle,
}: {
  doc: Document;
  active: boolean;
  onToggle: (path: string) => void;
}) {
  if (doc.file.binary || doc.file.truncated || !previewKind(doc.file.path)) return null;
  return (
    <div
      className="file-modes segment code-preview-toggle"
      role="radiogroup"
      aria-label="View"
      onKeyDown={(event) => radioKeys(event, (index) => {
        if ((index === 1) !== active) onToggle(doc.file.path);
      })}
    >
      <button type="button" role="radio" aria-checked={!active} tabIndex={!active ? 0 : -1} onClick={() => { if (active) onToggle(doc.file.path); }}>
        Code
      </button>
      <button type="button" role="radio" aria-checked={active} tabIndex={active ? 0 : -1} onClick={() => { if (!active) onToggle(doc.file.path); }}>
        Preview
      </button>
    </div>
  );
}

/** Returns BreadcrumbBar actions only when `doc` supports text preview, preserving root-level bar hiding. */
export function idePreviewActions(
  doc: Document,
  active: boolean,
  onToggle: (path: string) => void,
) {
  if (doc.file.binary || doc.file.truncated || !previewKind(doc.file.path)) return undefined;
  return <IdePreviewToggle doc={doc} active={active} onToggle={onToggle} />;
}

/** Shared preview body for markdown/CSV/mermaid/HTML/notebook files in the IDE workbench. */
export function IdeTextPreview({
  path,
  text,
  repoId,
}: {
  path: string;
  text: string;
  repoId?: string;
}) {
  return (
    <div className="code-preview" data-kind={previewKind(path) ?? "text"}>
      <div className="code-preview-body">
        <UnifiedFilePreview
          path={path}
          text={text}
          {...(repoId === undefined ? {} : { repoId })}
          renderMarkdown={(md, rId) => <Markdown text={md} {...(rId === undefined ? {} : { repoId: rId })} />}
          renderMermaid={(code) => <Mermaid code={code} />}
        />
      </div>
    </div>
  );
}

/** Renders binary, truncated, or preview-mode documents; returns null for ordinary editable code. */
export function renderIdeNonCodeDocument(
  doc: Document,
  session: CodeSession,
  row: ExplorerWorktree,
  files: FileHandoff,
  previewActive: boolean,
) {
  const path = doc.file.path;
  if (doc.file.binary) return <BinaryPreview session={session} doc={doc} row={row} files={files} />;
  if (doc.file.truncated) {
    return (
      <div className="code-center">
        <p>This file exceeds the preview limit.</p>
        <Button onClick={() => void session.open(path, true, undefined, true)}>Open full file</Button>
      </div>
    );
  }
  if (previewActive && previewKind(path)) {
    return (
      <IdeTextPreview
        path={path}
        text={doc.text}
        {...(session.root.repoId ? { repoId: session.root.repoId } : {})}
      />
    );
  }
  return null;
}
