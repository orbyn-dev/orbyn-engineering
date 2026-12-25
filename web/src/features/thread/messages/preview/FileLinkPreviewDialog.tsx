import { Check, Copy, ExternalLink, FolderOpen } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { fileLinkTarget } from "../../../../lib/links";
import { isMacClient } from "../../../../lib/platform";
import { toFailure } from "../../../../lib/useAsync";
import { languageForPath } from "../../../../product/composer/composerContext";
import { primaryEditor } from "../../../../product/composer/editorPreferences";
import { taskCheckout } from "../../../../product/projects/taskCheckout";
import { parseFileLocation } from "../../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import { highlight, type Token } from "../../../content";
import { reposApi } from "../../../repos";
import { useExplorer } from "../../../workspace";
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

export interface ResolvedPreviewLocation {
  projectId: string;
  threadId: string;
  checkoutPath: string;
  worktreePath: string;
  worktreeId?: string;
  repoId?: string;
}

export function parseLineRange(raw: string, fallbackLine: number | null): { startLine: number | null; endLine: number | null } {
  const parsed = parseFileLocation(raw, fallbackLine);
  return { startLine: parsed.line, endLine: parsed.endLine };
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}

export const cleanPath = (value: string) => value.replaceAll("\\", "/").replace(/\/+$/, "");

export function matchingWorktreeId(projectId: string, threadId: string, worktreePath: string, repoId?: string): string | undefined {
  const rows = useExplorer.getState().worktrees[projectId]?.data?.worktrees;
  if (!rows) return undefined;
  const target = cleanPath(worktreePath);
  const exact = rows.find((row) => cleanPath(row.path) === target);
  if (exact) return exact.id;
  if (!repoId) {
    const owned = rows.find((row) =>
      row.threads.some((item) => item.id === threadId) &&
      (target === cleanPath(row.path) || target.startsWith(`${cleanPath(row.path)}/`)),
    );
    if (owned) return owned.id;
  }
  return undefined;
}

type PreviewState =
  | { status: "loading" }
  | { status: "ready"; path: string; content: string; resolved: ResolvedPreviewLocation }
  | { status: "binary"; path: string; size: number; resolved: ResolvedPreviewLocation }
  | { status: "truncated"; path: string; size: number; maxBytes: number; resolved: ResolvedPreviewLocation }
  | { status: "error"; message: string };

export function FileLinkPreviewDialog({
  target,
  onClose,
  onOpenInCode,
}: {
  target: FileLinkPreviewTarget;
  onClose(): void;
  onOpenInCode(resolved?: ResolvedPreviewLocation): void;
}) {
  const [state, setState] = useState<PreviewState>({ status: "loading" });
  const [tokens, setTokens] = useState<Token[][] | null>(null);
  const [copied, setCopied] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const copyTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const parsed = useMemo(() => parseFileLocation(target.raw, target.line), [target.raw, target.line]);
  const range = useMemo(() => ({ startLine: parsed.line, endLine: parsed.endLine }), [parsed.line, parsed.endLine]);
  const revealLabel = isMacClient() ? "Reveal in Finder" : "Reveal in Explorer";

  useEffect(() => () => clearTimeout(copyTimer.current), []);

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
    setTokens(null);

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
        const effectiveRepoId =
          resolved.repo_id && resolved.repo_id !== thread.project_id ? resolved.repo_id : target.repoId;
        let worktreePath = thread.cwd;
        if (resolved.repo_id !== undefined) {
          if (!resolved.repo_id) {
            setState({ status: "error", message: "This file's checkout is unavailable." });
            return;
          }
          const folder = await reposApi().taskFolder(thread.id, controller.signal).catch(() => null);
          if (controller.signal.aborted) return;
          const checkout = taskCheckout(folder, thread.cwd, resolved.repo_id);
          if (!checkout) {
            setState({ status: "error", message: "This file's checkout is unavailable." });
            return;
          }
          worktreePath = checkout.path;
        }
        const file = await readThreadFile(thread.id, checkoutPath, controller.signal, effectiveRepoId);
        if (controller.signal.aborted) return;
        const worktreeId = matchingWorktreeId(thread.project_id, thread.id, worktreePath, effectiveRepoId);
        const location: ResolvedPreviewLocation = {
          projectId: thread.project_id,
          threadId: thread.id,
          checkoutPath,
          worktreePath,
          ...(worktreeId ? { worktreeId } : {}),
          ...(effectiveRepoId ? { repoId: effectiveRepoId } : {}),
        };
        if (file.binary) {
          setState({ status: "binary", path: checkoutPath, size: Number(file.size), resolved: location });
          return;
        }
        if (file.truncated) {
          setState({
            status: "truncated",
            path: checkoutPath,
            size: Number(file.size),
            maxBytes: Number(file.max_bytes),
            resolved: location,
          });
          return;
        }
        setState({ status: "ready", path: checkoutPath, content: file.content, resolved: location });
      } catch (failure) {
        if (controller.signal.aborted) return;
        setState({ status: "error", message: `Couldn't read file preview. ${toFailure(failure).message}` });
      }
    };

    void load();
    return () => controller.abort();
  }, [target.threadId, target.path, target.repoId]);

  const resolvedLocation =
    state.status === "ready" || state.status === "binary" || state.status === "truncated" ? state.resolved : undefined;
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

  // Syntax highlight the visible preview slice using the shared token highlighter.
  const sliceText = useMemo(() => (slice && !slice.pastEof ? slice.lines.map((entry) => entry.text).join("\n") : null), [slice]);
  const language = useMemo(() => languageForPath(displayPath), [displayPath]);
  useEffect(() => {
    if (sliceText === null || !language) {
      setTokens(null);
      return;
    }
    let live = true;
    void highlight(sliceText, language).then(
      (result) => {
        if (live) setTokens(result);
      },
      () => {
        if (live) setTokens(null);
      },
    );
    return () => {
      live = false;
    };
  }, [sliceText, language]);

  // Scroll the highlighted target line range into view once content mounts.
  useEffect(() => {
    if (state.status !== "ready" || range.startLine === null) return;
    const hit = bodyRef.current?.querySelector<HTMLElement>('[data-highlighted="true"]');
    hit?.scrollIntoView?.({ block: "center" });
  }, [state, range.startLine, range.endLine]);

  const copyExcerpt = async () => {
    if (state.status !== "ready") return;
    const clipboard = navigator.clipboard;
    if (!clipboard) {
      useUi.getState().pushToast("Couldn't copy. The clipboard is unavailable.");
      return;
    }
    const allLines = state.content.split(/\r?\n/);
    const text =
      range.startLine !== null && range.startLine <= allLines.length
        ? allLines.slice(range.startLine - 1, range.endLine ?? range.startLine).join("\n")
        : state.content;
    try {
      await clipboard.writeText(text);
      setCopied(true);
      clearTimeout(copyTimer.current);
      copyTimer.current = setTimeout(() => setCopied(false), 1500);
    } catch (failure) {
      useUi.getState().pushToast(`Couldn't copy. ${toFailure(failure).message}`);
    }
  };

  const revealInFileManager = async () => {
    const loc = resolvedLocation;
    if (!loc) return;
    try {
      const editors = await api.editors();
      const manager = editors.find((editor) => editor.file_manager);
      if (!manager) {
        useUi.getState().pushToast(`${revealLabel} is unavailable on this host.`);
        return;
      }
      await api.openInEditor(loc.threadId, {
        path: loc.checkoutPath,
        editor: manager.id,
        ...(loc.repoId ? { repo_id: loc.repoId } : {}),
      });
    } catch (failure) {
      useUi.getState().pushToast(`Couldn't reveal this file. ${toFailure(failure).message}`);
    }
  };

  const openInExternalEditor = async () => {
    const loc = resolvedLocation;
    if (!loc) return;
    try {
      const editors = await api.editors();
      const editor = primaryEditor(editors, useUi.getState().preferredEditor);
      if (!editor) {
        useUi.getState().pushToast("No external editor is installed.");
        return;
      }
      await api.openInEditor(loc.threadId, {
        path: loc.checkoutPath,
        editor: editor.id,
        ...(range.startLine ? { line: range.startLine } : {}),
        ...(range.startLine && parsed.column ? { column: parsed.column } : {}),
        ...(loc.repoId ? { repo_id: loc.repoId } : {}),
      });
    } catch (failure) {
      useUi.getState().pushToast(`Couldn't open in external editor. ${toFailure(failure).message}`);
    }
  };

  return (
    <Dialog
      title="Quick peek"
      aria-label={`File preview: ${displayPath}`}
      className="file-link-preview-dialog"
      showClose
      onClose={onClose}
      footer={
        <div className="file-link-preview-footer">
          <div className="file-link-preview-footer-secondary">
            <Button
              small
              tone="quiet"
              icon={copied ? <Check size={13} aria-hidden /> : <Copy size={13} aria-hidden />}
              disabled={state.status !== "ready"}
              onClick={() => void copyExcerpt()}
            >
              {copied ? "Copied" : "Copy"}
            </Button>
            <Button
              small
              tone="quiet"
              icon={<FolderOpen size={13} aria-hidden />}
              disabled={!resolvedLocation}
              onClick={() => void revealInFileManager()}
            >
              {revealLabel}
            </Button>
            <Button
              small
              tone="quiet"
              icon={<ExternalLink size={13} aria-hidden />}
              disabled={!resolvedLocation}
              onClick={() => void openInExternalEditor()}
            >
              Open in External Editor
            </Button>
          </div>
          <div className="file-link-preview-footer-primary">
            <Button tone="secondary" onClick={onClose}>
              Close
            </Button>
            <Button
              tone="primary"
              onClick={() => {
                onClose();
                onOpenInCode(resolvedLocation);
              }}
            >
              Open in Code
            </Button>
          </div>
        </div>
      }
    >
      <div className="file-link-preview-meta">
        <span className="file-link-preview-path" title={displayPath}>
          {displayPath}
        </span>
        {rangeLabel ? <span className="file-link-preview-range">{rangeLabel}</span> : null}
      </div>
      <div ref={bodyRef} className="file-link-preview-body" data-dialog-focus tabIndex={0}>
        {state.status === "loading" ? (
          <p className="file-link-preview-status" role="status">
            Loading file preview…
          </p>
        ) : state.status === "binary" ? (
          <p className="file-link-preview-status" role="status">
            Binary file ({formatBytes(state.size)}) cannot be previewed inline. Use {revealLabel} or Open in External Editor to inspect it.
          </p>
        ) : state.status === "truncated" ? (
          <p className="file-link-preview-status" role="status">
            File is too large for quick preview ({formatBytes(state.size)} exceeds {formatBytes(state.maxBytes)}). Use Open in Code or Open in External Editor to inspect it.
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
              {slice.lines.map((entry, index) => {
                const hit =
                  range.startLine !== null &&
                  entry.number >= range.startLine &&
                  entry.number <= (range.endLine ?? range.startLine);
                const lineTokens = tokens?.[index];
                const validTokens =
                  lineTokens && lineTokens.map((token) => token.content).join("") === entry.text ? lineTokens : null;
                return (
                  <span
                    key={entry.number}
                    className={hit ? "file-link-preview-line file-link-preview-line-hit" : "file-link-preview-line"}
                    data-highlighted={hit ? "true" : undefined}
                  >
                    <span className="file-link-preview-num">{entry.number}</span>
                    <span className="file-link-preview-text">
                      {validTokens
                        ? validTokens.map((token, tokenIndex) => (
                            <span key={tokenIndex} style={token.color ? { color: token.color } : undefined}>
                              {token.content}
                            </span>
                          ))
                        : entry.text}
                    </span>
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
            ? `Showing the first ${MAX_PREVIEW_LINES} lines of this range (${slice.total} lines total). Use Open in Code for the full file.`
            : `Showing an excerpt of ${slice.total} lines. Use Open in Code for the full file.`}
        </p>
      ) : null}
    </Dialog>
  );
}
