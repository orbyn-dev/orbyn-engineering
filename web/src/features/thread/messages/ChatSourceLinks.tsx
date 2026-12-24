import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { fileLinkTarget } from "../../../lib/links";
import { taskCheckout } from "../../../product/projects/taskCheckout";
import { parseFileLocation } from "../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { MarkdownSourceContext } from "../../content";
import { api } from "../api";
import { effectiveMode, useIdeMode } from "../../ide";
import { reposApi } from "../../repos";
import { useExplorer } from "../../workspace";
import {
  FileLinkPreviewDialog,
  type FileLinkPreviewTarget,
  type ResolvedPreviewLocation,
} from "./preview/FileLinkPreviewDialog";

let pending: AbortController | null = null;

const cleanPath = (value: string) => value.replaceAll("\\", "/").replace(/\/+$/, "");
const foldForCompare = (value: string) => (/^(?:[a-z]:|\/\/)/i.test(value) ? value.toLowerCase() : value);

function relativeDirPath(path: string, cwd: string): string | undefined {
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f]/.test(path)) return undefined;
  const cleanTarget = cleanPath(path);
  const cleanCwd = cleanPath(cwd);
  if (cleanTarget === "." || foldForCompare(cleanTarget) === foldForCompare(cleanCwd)) return ".";
  if (/^(?:[\\/]|[a-z]:)/i.test(path)) {
    const prefix = `${foldForCompare(cleanCwd)}/`;
    if (foldForCompare(cleanTarget).startsWith(prefix)) {
      return cleanTarget.slice(cleanCwd.length + 1);
    }
    return undefined;
  }
  const stripped = cleanTarget.replace(/^(?:\.\/)+/, "");
  return stripped || ".";
}

function matchingWorktreeId(projectId: string, threadId: string, worktreePath: string, repoId?: string): string | undefined {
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

export interface OpenChatSourceOptions {
  directory?: boolean;
  endLine?: number | null;
}

/** Resolve the message's own checkout, including a worker displayed inside its parent chat. */
export async function openChatSource(
  threadId: string | null,
  path: string,
  line: number | null,
  raw = path,
  repoId?: string,
  options: OpenChatSourceOptions = {},
) {
  pending?.abort();
  const thread = threadId ? useWorkspace.getState().threads[threadId] : null;
  const unavailable = () => useUi.getState().pushToast("This file’s checkout is unavailable. Reopen its folder in Code.");
  const outside = () => useUi.getState().pushToast("That path is outside this checkout.");
  if (!thread?.project_id || thread.project_removed || thread.scratch || !thread.cwd.trim()) return unavailable();
  const absolute = /^(?:[\\/]|[a-z]:)/i;
  const relative = options.directory
    ? relativeDirPath(path, thread.cwd)
    : absolute.test(path)
      ? fileLinkTarget(path, thread.cwd)?.path
      : path;
  if (!relative || absolute.test(relative) || relative.split(/[\\/]/).includes("..")) return outside();
  const parsed = parseFileLocation(raw, line);
  const suffix = line === null ? null : /(?:#L\d+C|:\d+:)(\d+)$/.exec(raw);
  const column = suffix ? Number(suffix[1]) : parsed.column;
  if (column !== null && (!Number.isSafeInteger(column) || column < 1)) return unavailable();
  const effectiveLine = line ?? parsed.line;
  const effectiveEndLine = options.endLine ?? parsed.endLine;

  const lookup = new AbortController();
  pending = lookup;
  const hash = window.location.hash;
  const cancel = () => lookup.abort();
  window.addEventListener("hashchange", cancel);
  // Don't navigate away from a new interaction while a Chat link is still resolving.
  for (const type of ["pointerdown", "keydown", "input"]) {
    document.addEventListener(type, cancel, { capture: true, signal: lookup.signal });
  }
  const stop = useIdeMode.subscribe((next, previous) => {
    if (next.localMode !== previous.localMode || next.location !== previous.location ||
        effectiveMode(next) !== effectiveMode(previous)) cancel();
  });
  const current = () => {
    const latest = useWorkspace.getState().threads[thread.id];
    return !lookup.signal.aborted && hash === window.location.hash && latest?.cwd === thread.cwd
      && latest.project_id === thread.project_id && !latest.project_removed && !latest.scratch;
  };
  try {
    let target = relative;
    let resolvedRepoId: string | undefined = repoId;
    let worktreePath = thread.cwd;

    if (options.directory) {
      // Real orbynd's resolve_thread_path enforces `.is_file()` and returns `checkout_path: null` for directories.
      // Resolve task-folder secondary checkouts directly (including `relative === "."`) without calling resolveThreadPath.
      target = relative;
      if (repoId) {
        const folder = await reposApi().taskFolder(thread.id, lookup.signal);
        if (!current()) return;
        const checkout = taskCheckout(folder, thread.cwd, repoId);
        if (!checkout) return unavailable();
        worktreePath = checkout.path;
        resolvedRepoId = repoId;
      } else if (relative !== ".") {
        const folder = await reposApi().taskFolder(thread.id, lookup.signal).catch(() => null);
        if (!current()) return;
        if (folder && folder.repos.length > 0) {
          const [first, ...rest] = relative.split("/");
          const matched = folder.repos.filter((repo) => repo.name === first);
          if (matched.length === 1 && matched[0]) {
            const checkout = taskCheckout(folder, thread.cwd, matched[0].repo_id);
            if (!checkout) return unavailable();
            worktreePath = checkout.path;
            resolvedRepoId = matched[0].repo_id;
            target = rest.length > 0 ? rest.join("/") : ".";
          }
        }
      }
    } else {
      const resolved = await api.resolveThreadPath(thread.id, {
        cwd: thread.cwd, path: relative, basis: "thread", ...(repoId ? { repo_id: repoId } : {}),
      }, lookup.signal);
      if (!current()) return;
      if (resolved.cwd !== thread.cwd || (repoId && resolved.repo_id !== repoId)) return unavailable();
      const resolvedTarget = resolved.checkout_path;
      if (!resolvedTarget || absolute.test(resolvedTarget) || resolvedTarget.split(/[\\/]/).includes("..")) return outside();
      target = resolvedTarget;
      resolvedRepoId = resolved.repo_id;
      if (resolved.repo_id !== undefined) {
        if (!resolved.repo_id) return unavailable();
        const folder = await reposApi().taskFolder(thread.id, lookup.signal);
        if (!current()) return;
        const checkout = taskCheckout(folder, thread.cwd, resolved.repo_id);
        if (!checkout) return unavailable();
        worktreePath = checkout.path;
      }
    }

    const effectiveRepoId = resolvedRepoId && resolvedRepoId !== thread.project_id ? resolvedRepoId : undefined;
    const worktreeId = matchingWorktreeId(thread.project_id, thread.id, worktreePath, effectiveRepoId);
    stop();
    await useIdeMode.getState().openInIde({
      project_id: thread.project_id,
      path: target,
      line: options.directory ? null : effectiveLine,
      ...(effectiveEndLine && !options.directory ? { endLine: effectiveEndLine } : {}),
      column: options.directory ? null : column,
      switch_to_ide: true,
      worktreePath,
      ...(worktreeId ? { worktreeId } : {}),
      ...(effectiveRepoId ? { repoId: effectiveRepoId } : {}),
      ...(options.directory ? { directory: true } : {}),
    });
  } catch {
    if (current()) unavailable();
  } finally {
    stop();
    lookup.abort();
    window.removeEventListener("hashchange", cancel);
    if (pending === lookup) pending = null;
  }
}

/** Reveal and expand a directory in Code Explorer instead of opening it as a file tab. */
export async function openChatFolder(threadId: string | null, path: string, repoId?: string) {
  await openChatSource(threadId, path, null, path, repoId, { directory: true });
}

type QuickPeekFn = (target: FileLinkPreviewTarget) => void;
const ChatQuickPeekContext = createContext<QuickPeekFn | null>(null);

export function useChatQuickPeek(): QuickPeekFn | null {
  return useContext(ChatQuickPeekContext);
}

export function ChatSourceLinks({ threadId, children }: { threadId: string | null; children: ReactNode }) {
  const [preview, setPreview] = useState<FileLinkPreviewTarget | null>(null);
  const altActivation = useRef(false);

  // Detect Alt/Option+Click (or Alt+Enter/Space) on markdown file links without wrapping children.
  useEffect(() => {
    const captureClick = (event: MouseEvent) => {
      altActivation.current = event.altKey;
    };
    const clearClick = () => {
      altActivation.current = false;
    };
    const captureKey = (event: KeyboardEvent) => {
      if (event.altKey && (event.key === "Enter" || event.key === " ")) {
        altActivation.current = true;
      }
    };
    document.addEventListener("click", captureClick, true);
    document.addEventListener("click", clearClick, false);
    document.addEventListener("keydown", captureKey, true);
    document.addEventListener("keyup", clearClick, false);
    return () => {
      document.removeEventListener("click", captureClick, true);
      document.removeEventListener("click", clearClick, false);
      document.removeEventListener("keydown", captureKey, true);
      document.removeEventListener("keyup", clearClick, false);
    };
  }, []);

  const openQuickPeek = useCallback((target: FileLinkPreviewTarget) => {
    setPreview(target);
  }, []);

  const openFromMarkdown = useCallback(
    (sourceThreadId: string | null, path: string, line: number | null, raw = path, repoId?: string) => {
      const peek = altActivation.current;
      altActivation.current = false;
      if (peek) {
        setPreview({ threadId: sourceThreadId, path, line, raw, repoId });
        return;
      }
      void openChatSource(sourceThreadId, path, line, raw, repoId);
    },
    [],
  );

  const closePreview = useCallback(() => setPreview(null), []);
  const source = useMemo(() => ({ threadId, open: openFromMarkdown }), [threadId, openFromMarkdown]);

  const openPreviewInCode = useCallback(
    (resolved?: ResolvedPreviewLocation) => {
      if (!preview) return;
      if (resolved) {
        const parsed = parseFileLocation(preview.raw, preview.line);
        const effectiveLine = preview.line ?? parsed.line;
        void useIdeMode.getState().openInIde({
          project_id: resolved.projectId,
          path: resolved.checkoutPath,
          line: effectiveLine,
          ...(parsed.endLine ? { endLine: parsed.endLine } : {}),
          column: parsed.column,
          switch_to_ide: true,
          worktreePath: resolved.worktreePath,
          ...(resolved.worktreeId ? { worktreeId: resolved.worktreeId } : {}),
          ...(resolved.repoId ? { repoId: resolved.repoId } : {}),
        });
        return;
      }
      void openChatSource(preview.threadId, preview.path, preview.line, preview.raw, preview.repoId);
    },
    [preview],
  );

  return (
    <ChatQuickPeekContext.Provider value={openQuickPeek}>
      <MarkdownSourceContext.Provider value={source}>
        {children}
        {preview ? (
          <FileLinkPreviewDialog
            target={preview}
            onClose={closePreview}
            onOpenInCode={openPreviewInCode}
          />
        ) : null}
      </MarkdownSourceContext.Provider>
    </ChatQuickPeekContext.Provider>
  );
}
