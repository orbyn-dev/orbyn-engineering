import { useEffect, useState } from "react";
import { ExternalLink, FolderOpen } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { rawUrl } from "../../../product/media/media";
import { projectImageCandidateUrl } from "../../../product/projects/projectImages";
import { Button } from "../../../ui/controls";
import { FileTypeIcon } from "../../content";
import { extensionOfPath } from "../editor/extraGrammars";
import { nameOf, type CodeSession, type Document } from "../session/codeSession";
import type { FileHandoff } from "../tools/useFileHandoff";
import { openInOutsideEditor, revealInFinder } from "./tabUtils";

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "bmp", "avif"]);

export type BinaryPreviewKind = "image" | "pdf" | "other";

export function binaryPreviewKind(path: string): BinaryPreviewKind {
  const ext = extensionOfPath(path);
  if (IMAGE_EXTS.has(ext)) return "image";
  if (ext === "pdf") return "pdf";
  return "other";
}

interface BinaryPreviewProps {
  session: CodeSession;
  doc: Document;
  row: ExplorerWorktree;
  files?: FileHandoff;
}

export function BinaryPreview({ session, doc, row, files }: BinaryPreviewProps) {
  const path = doc.file.path;
  const kind = binaryPreviewKind(path);
  const [imageFailed, setImageFailed] = useState(false);

  useEffect(() => {
    setImageFailed(false);
  }, [path, doc.file.revision]);

  const threadId = files?.target ?? row.threads[0]?.id;
  const previewUrl = threadId
    ? rawUrl(threadId, path, false, session.root.repoId)
    : kind === "image" && row.is_main && !session.root.repoId
      ? projectImageCandidateUrl(session.root.projectId, path)
      : null;

  const sizeLabel = `${Number(doc.file.size).toLocaleString()} bytes`;
  const canOpenOutside = canSendPersonKey() && typeof session.api.openOutside === "function";

  const actions = (
    <div className="code-preview-actions">
      <Button small tone="quiet" disabled={!canOpenOutside} icon={<FolderOpen size={14} />}
        onClick={() => { void revealInFinder(session, path); }}>
        Reveal in Finder
      </Button>
      <Button small tone="quiet" disabled={!canOpenOutside} icon={<ExternalLink size={14} />}
        onClick={() => { void openInOutsideEditor(session, path, files); }}>
        Open in an outside editor
      </Button>
    </div>
  );

  if (kind === "image" && previewUrl && !imageFailed) {
    return (
      <div className="code-preview" data-kind="image">
        <div className="code-preview-bar">
          <FileTypeIcon path={path} size={14} />
          <span className="code-preview-meta">{nameOf(path)} · {sizeLabel}</span>
          {actions}
        </div>
        <div className="code-preview-stage">
          <img
            className="code-preview-img"
            src={previewUrl}
            alt={nameOf(path)}
            crossOrigin="anonymous"
            onError={() => setImageFailed(true)}
          />
        </div>
      </div>
    );
  }

  if (kind === "pdf" && previewUrl) {
    return (
      <div className="code-preview" data-kind="pdf">
        <div className="code-preview-bar">
          <FileTypeIcon path={path} size={14} />
          <span className="code-preview-meta">{nameOf(path)} · {sizeLabel}</span>
          {actions}
        </div>
        <iframe className="code-preview-pdf" title={nameOf(path)} src={previewUrl} />
      </div>
    );
  }

  return (
    <div className="code-center code-binary-card">
      <FileTypeIcon path={path} size={28} />
      <p>Binary file · {sizeLabel}</p>
      {actions}
    </div>
  );
}
