import { useEffect, useMemo, useState } from "react";
import { fileLinkTarget } from "../../../../lib/links";
import { toFailure } from "../../../../lib/useAsync";
import { useWorkspace } from "../../../../product/state/workspace";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import { api, readThreadFile } from "../../api";
import "./fileLinkPreviewDialog.css";

const CONTEXT_LINES = 20;
const MAX_DEFAULT_LINES = 120;
const MAX_PREVIEW_LINES = 400;
const ABSOLUTE_PATH = /^(?:[\\/]|[a-z]:)/i;

export interface FileLinkPreviewTarget {
  threadId: string | null;
  path: string;
  line: number | null;
  raw: string;
  repoId?: string;
}

export function parseLineRange(raw: string, fallbackLine: number | null): { startLine: number | null; endLine: number | null } {
  const hashRange = /#L(\d+)(?:C\d+)?(?:-L?(\d+)(?:C\d+)?)?$/i.exec(raw);
  if (hashRange) {
    const start = Number(hashRange[1]);
    const end = hashRange[2] ? Number(hashRange[2]) : null;
    if (Number.isSafeInteger(start) && start >= 1) {
      return { startLine: start, endLine: end && Number.isSafeInteger(end) && end >= start ? end : null };
    }
  }
  const colonRange = /:(\d+)-(\d+)$/.exec(raw);
  if (colonRange) {
    const start = Number(colonRange[1]);
    const end = Number(colonRange[2]);
    if (Number.isSafeInteger(start) && start >= 1 && Number.isSafeInteger(end) && end >= start) {
      return { startLine: start, endLine: end };
    }
  }
  return { startLine: fallbackLine, endLine: null };
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}

type PreviewState =
  | { status: "loading" }
  | { status: "ready"; path: string; content: string }
  | { status: "binary"; path: string; size: number }
  | { status: "truncated"; path: string; size: number; maxBytes: number }
  | { status: "error"; message: string };

export function FileLinkPreviewDialog({
  target,
  onClose,
  onOpenInEditor,
}: {
  target: FileLinkPreviewTarget;
  onClose(): void;
  onOpenInEditor(): void;
}) {
  const [state, setState] = useState<PreviewState>({ status: "loading" });
  const range = useMemo(() => parseLineRange(target.raw, target.line), [target.raw, target.line]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing) return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [onClose]);

  useEffect(() => {
    const controller = new AbortController();
    setState({ status: "loading" });

    const load = async () => {
      const thread = target.threadId ? useWorkspace.getState().threads[target.threadId] : null;
      if (!thread?.project_id || thread.project_removed || thread.scratch || !thread.cwd.trim()) {
        setState({ status: "error", message: "This file's checkout is unavailable." });
        return;
      }
      const relative = ABSOLUTE_PATH.test(target.path) ? fileLinkTarget(target.path, thread.cwd)?.path : target.path;
      if (!relative || ABSOLUTE_PATH.test(relative) || relative.split(/[\\/]/).includes("..")) {
        setState({ status: "error", message: "That path is outside this checkout." });
        return;
      }
      try {
        const resolved = await api.resolveThreadPath(
          thread.id,
          { cwd: thread.cwd, path: relative, basis: "thread", ...(target.repoId ? { repo_id: target.repoId } : {}) },
          controller.signal,
        );
        if (controller.signal.aborted) return;
        const checkoutPath = resolved.checkout_path;
        if (
          resolved.cwd !== thread.cwd ||
          (target.repoId && resolved.repo_id !== target.repoId) ||
          !checkoutPath ||
          ABSOLUTE_PATH.test(checkoutPath) ||
          checkoutPath.split(/[\\/]/).includes("..")
        ) {
          setState({ status: "error", message: "That path is outside this checkout." });
          return;
        }
        const file = await readThreadFile(thread.id, checkoutPath, controller.signal, resolved.repo_id ?? target.repoId);
        if (controller.signal.aborted) return;
        if (file.binary) {
          setState({ status: "binary", path: checkoutPath, size: Number(file.size) });
          return;
        }
        if (file.truncated) {
          setState({ status: "truncated", path: checkoutPath, size: Number(file.size), maxBytes: Number(file.max_bytes) });
          return;
        }
        setState({ status: "ready", path: checkoutPath, content: file.content });
      } catch (failure) {
        if (controller.signal.aborted) return;
        setState({ status: "error", message: `Couldn't read file preview. ${toFailure(failure).message}` });
      }
    };

    void load();
    return () => controller.abort();
  }, [target.threadId, target.path, target.repoId]);

  const displayPath =
    state.status === "ready" || state.status === "binary" || state.status === "truncated" ? state.path : target.path;
  const rangeLabel =
    range.startLine === null
      ? null
      : range.endLine && range.endLine > range.startLine
        ? `Lines ${range.startLine}–${range.endLine}`
        : `Line ${range.startLine}`;

  const slice = useMemo(() => {
    if (state.status !== "ready") return null;
    const allLines = state.content.split(/\r?\n/);
    const total = allLines.length;
    if (range.startLine !== null) {
      if (range.startLine > total) {
        return { lines: [], truncated: false, capped: false, pastEof: true, total };
      }
      const endTarget = range.endLine ?? range.startLine;
      const from = Math.max(1, range.startLine - CONTEXT_LINES);
      const uncappedTo = Math.min(total, endTarget + CONTEXT_LINES);
      const to = Math.min(uncappedTo, from + MAX_PREVIEW_LINES - 1);
      return {
        lines: allLines.slice(from - 1, to).map((text, index) => ({ number: from + index, text })),
        truncated: from > 1 || to < total,
        capped: to < uncappedTo,
        pastEof: false,
        total,
      };
    }
    const to = Math.min(total, MAX_DEFAULT_LINES);
    return {
      lines: allLines.slice(0, to).map((text, index) => ({ number: index + 1, text })),
      truncated: to < total,
      capped: false,
      pastEof: false,
      total,
    };
  }, [state, range.startLine, range.endLine]);

  return (
    <Dialog
      title="File preview"
      aria-label={`File preview: ${displayPath}`}
      className="file-link-preview-dialog"
      showClose
      onClose={onClose}
      footer={
        <>
          <Button tone="secondary" onClick={onClose}>
            Close
          </Button>
          <Button
            tone="primary"
            onClick={() => {
              onClose();
              onOpenInEditor();
            }}
          >
            Open in editor
          </Button>
        </>
      }
    >
      <div className="file-link-preview-meta">
        <span className="file-link-preview-path" title={displayPath}>
          {displayPath}
        </span>
        {rangeLabel ? <span className="file-link-preview-range">{rangeLabel}</span> : null}
      </div>
      <div className="file-link-preview-body" data-dialog-focus tabIndex={0}>
        {state.status === "loading" ? (
          <p className="file-link-preview-status" role="status">
            Loading file preview…
          </p>
        ) : state.status === "binary" ? (
          <p className="file-link-preview-status" role="status">
            Binary file ({formatBytes(state.size)}) cannot be previewed inline. Use Open in editor to inspect it.
          </p>
        ) : state.status === "truncated" ? (
          <p className="file-link-preview-status" role="status">
            File is too large for quick preview ({formatBytes(state.size)} exceeds {formatBytes(state.maxBytes)}). Use Open in editor to view it.
          </p>
        ) : state.status === "error" ? (
          <p className="file-link-preview-error" role="alert">
            {state.message}
          </p>
        ) : slice?.pastEof ? (
          <p className="file-link-preview-status" role="status">
            Line {range.startLine} is past the end of this file ({slice.total} {slice.total === 1 ? "line" : "lines"}).
          </p>
        ) : slice ? (
          <pre className="file-link-preview-code">
            <code>
              {slice.lines.map((entry) => {
                const hit =
                  range.startLine !== null &&
                  entry.number >= range.startLine &&
                  entry.number <= (range.endLine ?? range.startLine);
                return (
                  <span
                    key={entry.number}
                    className={hit ? "file-link-preview-line file-link-preview-line-hit" : "file-link-preview-line"}
                    data-highlighted={hit ? "true" : undefined}
                  >
                    <span className="file-link-preview-num">{entry.number}</span>
                    <span className="file-link-preview-text">{entry.text}</span>
                  </span>
                );
              })}
            </code>
          </pre>
        ) : null}
      </div>
      {slice?.truncated ? (
        <p className="file-link-preview-note">
          {slice.capped
            ? `Showing the first ${MAX_PREVIEW_LINES} lines of this range (${slice.total} lines total). Use Open in editor for the full file.`
            : `Showing an excerpt of ${slice.total} lines. Use Open in editor for the full file.`}
        </p>
      ) : null}
    </Dialog>
  );
}
