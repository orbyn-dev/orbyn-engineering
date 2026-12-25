import "../../styles/documents.css";
import "../../styles/diff.css";
import type { ReactNode } from "react";
import { mediaKind, type MediaKind } from "../media/media";
import { DocumentViewer, officeKind, type OfficeRun } from "./DocumentViewer";
import { FileBytes, FileMedia } from "./FileMedia";
import { FilePreview, previewKind, type FilePreviewRenderers, type PreviewKind } from "./FilePreview";
import { ZipViewer, isZipPath } from "./ZipViewer";
import type { OfficeKind } from "./officeModel";

export type FilePreviewCategory = "media" | "zip" | "office" | "text-preview" | "binary";

export interface ClassifiedFilePreview {
  category: FilePreviewCategory;
  media: MediaKind | null;
  zip: boolean;
  office: OfficeKind | null;
  text: PreviewKind | null;
}

/** Single canonical classifier shared by Chat right panel and Code IDE workbench. */
export function classifyFilePreview(path: string): ClassifiedFilePreview {
  const media = mediaKind(path);
  if (media) return { category: "media", media, zip: false, office: null, text: null };
  if (isZipPath(path)) return { category: "zip", media: null, zip: true, office: null, text: null };
  const office = officeKind(path);
  if (office) return { category: "office", media: null, zip: false, office, text: null };
  const text = previewKind(path);
  if (text) return { category: "text-preview", media: null, zip: false, office: null, text };
  return { category: "binary", media: null, zip: false, office: null, text: null };
}

export interface UnifiedFilePreviewProps extends FilePreviewRenderers {
  path: string;
  threadId?: string | null;
  repoId?: string;
  size?: number;
  text?: string;
  /** Pre-resolved media URL (used by IDE when a main worktree image has no open thread). */
  mediaUrl?: string | null;
  imgClassName?: string;
  frameClassName?: string;
  onImageError?: () => void;
  officeRun?: OfficeRun;
  /** Custom fallback rendered for unrecognized binary files or failed media. */
  binaryFallback?: ReactNode;
}

/**
 * Shared file preview surface for Office (`.docx`/`.xlsx`), ZIP archives, media
 * (image/video/audio/pdf/font), structured text (markdown/csv/mermaid/html/notebook),
 * and binary hex inspection. Used by both `features/panels/` and `features/ide/`.
 */
export function UnifiedFilePreview({
  path,
  threadId,
  repoId,
  size,
  text,
  mediaUrl,
  imgClassName,
  frameClassName,
  onImageError,
  officeRun,
  binaryFallback,
  renderMarkdown,
  renderMermaid,
}: UnifiedFilePreviewProps) {
  const info = classifyFilePreview(path);

  if (info.media) {
    if (!threadId && !mediaUrl) return <>{binaryFallback ?? null}</>;
    return (
      <FileMedia
        kind={info.media}
        threadId={threadId ?? ""}
        path={path}
        {...(repoId === undefined ? {} : { repoId })}
        {...(mediaUrl ? { url: mediaUrl } : {})}
        {...(imgClassName ? { imgClassName } : {})}
        {...(frameClassName ? { frameClassName } : {})}
        {...(onImageError ? { onImageError } : {})}
      />
    );
  }

  if (info.zip && threadId) {
    return (
      <ZipViewer
        threadId={threadId}
        path={path}
        {...(size === undefined ? {} : { size })}
        {...(repoId === undefined ? {} : { repoId })}
        renderMarkdown={renderMarkdown}
        renderMermaid={renderMermaid}
      />
    );
  }

  if (info.office && threadId) {
    return (
      <DocumentViewer
        threadId={threadId}
        path={path}
        kind={info.office}
        {...(size === undefined ? {} : { size })}
        {...(repoId === undefined ? {} : { repoId })}
        {...(officeRun ? { run: officeRun } : {})}
      />
    );
  }

  if (info.text && text !== undefined) {
    return (
      <FilePreview
        kind={info.text}
        text={text}
        {...(repoId === undefined ? {} : { repoId })}
        renderMarkdown={renderMarkdown}
        renderMermaid={renderMermaid}
      />
    );
  }

  if (binaryFallback !== undefined) return <>{binaryFallback}</>;
  if (threadId && size !== undefined) {
    return (
      <FileBytes
        threadId={threadId}
        path={path}
        size={size}
        as="hex"
        {...(repoId === undefined ? {} : { repoId })}
      />
    );
  }
  return null;
}
