import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, request } from "../../../api/client";
import { canSendPersonKey } from "../../../api/personKey";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import type { OpenCheckoutFileOutside } from "../../../generated/OpenCheckoutFileOutside";
import { isMacClient } from "../../../lib/platform";
import { chipId, languageForPath } from "../../../product/composer/composerContext";
import { primaryEditor } from "../../../product/composer/editorPreferences";
import { taskCheckout } from "../../../product/projects/taskCheckout";
import { reposApi } from "../../repos";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { parseRoute, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { codeRoots, type CodeRoot } from "../api";
import { useIdeMode } from "../ideModeStore";
import { errorText, type CodeSession } from "../session/codeSession";

export type FileHandoffSelection = { line: number; end: number; text: string };
export type OutsidePosition = { line?: number; column?: number };

export type FileHandoff = {
  target?: string;
  running?: boolean;
  canOpenOutside: boolean;
  revealLabel: string;
  attach(path: string, selection?: FileHandoffSelection): void;
  sendSelectionToChat(path: string, selection: FileHandoffSelection): void;
  outside(path: string, position?: OutsidePosition): void;
  reveal(path: string): void;
};

/** Membership alone can include a thread rooted in a subfolder. Its relative paths differ. */
type Task = { thread: string; cwd: string; repo: string; name: string; path: string };
const slash = (path: string) => path.startsWith("/") ? path : path.replaceAll("\\", "/");
const encode = encodeURIComponent;

async function verifyTask(thread: string, cwd: string, repo: string, signal: AbortSignal): Promise<Task | undefined> {
  const checkout = taskCheckout(await reposApi().taskFolder(thread, signal), cwd, repo);
  if (checkout) return { thread, cwd, repo, ...checkout };
}

/** Checkout-scoped open/reveal route (#4756): works in Code mode without needing a Chat thread. */
export function openCheckoutOutside(root: CodeRoot, body: OpenCheckoutFileOutside, signal?: AbortSignal) {
  if (!root.projectId || !root.worktreeId || !root.revision) {
    throw new Error("Reopen this checkout to continue.");
  }
  const query = new URLSearchParams({ checkout_revision: root.revision });
  if (root.repoId) query.set("repo_id", root.repoId);
  return request<void>(
    "POST",
    `/api/projects/${encode(root.projectId)}/worktrees/${encode(root.worktreeId)}/files/open-outside?${query}`,
    body,
    signal,
  );
}

/** Clean standalone helper for editor context menus (IDE-P09) and docked Chat (IDE-P08). */
export function sendSelectionToThread(
  threadId: string,
  params: {
    path: string;
    selection?: FileHandoffSelection;
    repoId?: string;
    repoName?: string;
    switchToChat?: boolean;
  },
) {
  useComposerChips.getState().add(threadId, {
    id: chipId(),
    kind: "file",
    path: params.path,
    ...(params.repoId ? { repoId: params.repoId } : {}),
    ...(params.repoName ? { repoName: params.repoName } : {}),
    language: languageForPath(params.path),
    line: params.selection?.line ?? null,
    endLine: params.selection?.end,
    excerpt: params.selection?.text ?? null,
  });
  if (params.switchToChat !== false) {
    void useIdeMode.getState().setMode("ade");
  }
}

export function matchingChat(root: CodeRoot, row: ExplorerWorktree, task?: Task) {
  const route = parseRoute(window.location.hash);
  const thread = route.name === "thread" ? useWorkspace.getState().threads[route.id] : undefined;
  if (!thread || thread.project_id !== root.projectId || thread.scratch ||
      thread.lifecycle?.archived_at || thread.project_removed || row.id !== root.worktreeId ||
      row.checkout_revision !== root.revision) return;
  if (!root.repoId && slash(thread.cwd) === slash(row.path) && row.threads.some(item => item.id === thread.id)) {
    return thread.id;
  }
  // Secondary repository main checkout: allow matching a main-checkout thread of this project
  // (or an explicitly linked thread in this checkout) instead of unconditionally disabling handoff.
  if (root.repoId && row.is_main && (
    !thread.worktree ||
    slash(thread.cwd) === slash(row.path) ||
    row.threads.some(item => item.id === thread.id)
  )) {
    return thread.id;
  }
  if (!row.is_main && task?.thread === thread.id && task.cwd === thread.cwd && task.repo === (root.repoId ?? root.projectId)
      && slash(task.path) === slash(row.path)) return thread.id;
}

export function useFileHandoff(session: CodeSession, row: ExplorerWorktree): FileHandoff {
  const { root } = session;
  // Subscribe to hashchange so switching threads updates the active Chat target live.
  const route = useRoute();
  const thread = useWorkspace(state => route.name === "thread" ? state.threads[route.id] : undefined);
  const [proof, setProof] = useState<{ row: ExplorerWorktree; task?: Task }>();
  const task = proof?.row === row ? proof.task : undefined;
  const repo = root.repoId ?? root.projectId;
  const id = thread?.id;
  const cwd = thread?.cwd;
  useEffect(() => {
    if (!id || !cwd || thread?.project_id !== root.projectId || row.is_main ||
        !slash(row.path).startsWith(slash(cwd).replace(/\/+$/, "") + "/")) return;
    const ctrl = new AbortController();
    void verifyTask(id, cwd, repo, ctrl.signal).catch(() => undefined).then(verified => {
      if (!ctrl.signal.aborted) setProof({ row, task: verified });
    });
    return () => ctrl.abort();
  }, [id, cwd, thread?.project_id, root.projectId, repo, row]);
  const target = matchingChat(root, row, task);
  const canOpenOutside = Boolean(
    canSendPersonKey() &&
    root.projectId &&
    root.worktreeId &&
    root.revision &&
    row.read_only_reason !== "missing",
  );
  const revealLabel = isMacClient() ? "Reveal in Finder" : "Reveal in Explorer";
  const pending = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => pending.current?.abort(), [session, target]);

  async function verifyCheckout(signal: AbortSignal, version: number): Promise<ExplorerWorktree> {
    const roots = await codeRoots(root.projectId, root.repoId, signal);
    const fresh = roots.worktrees.find(item => item.id === root.worktreeId);
    if (!fresh || roots.project_id !== root.projectId || version !== session.store.getState().version ||
        fresh.checkout_revision !== root.revision || fresh.path !== row.path) {
      throw new Error("This checkout changed. Refresh and try again.");
    }
    return fresh;
  }

  async function attachToChat(path: string, selection?: FileHandoffSelection) {
    const mismatch = "Open a Chat session in this checkout first.";
    if (!target || matchingChat(root, row, task) !== target) {
      session.store.setState({ error: mismatch });
      return;
    }
    pending.current?.abort();
    const controller = new AbortController();
    pending.current = controller;
    const { signal } = controller;
    const version = session.store.getState().version;
    try {
      const [roots, verified] = await Promise.all([
        codeRoots(root.projectId, root.repoId, signal),
        task ? verifyTask(target, task.cwd, repo, signal) : undefined,
      ]);
      if (signal.aborted) return;
      const fresh = roots.worktrees.find(item => item.id === root.worktreeId);
      if (!fresh || roots.project_id !== root.projectId || version !== session.store.getState().version ||
          fresh.path !== row.path || verified?.name !== task?.name || matchingChat(root, fresh, verified) !== target) {
        throw new Error(mismatch);
      }
      sendSelectionToThread(target, {
        path,
        selection,
        repoId: root.repoId,
        repoName: verified?.name ?? (root.repoId ? row.name : undefined),
        switchToChat: true,
      });
    } catch (failure) {
      if (!signal.aborted) session.store.setState({ error: errorText(failure) });
    }
  }

  async function openOutside(path: string, options: { reveal?: boolean; line?: number; column?: number }) {
    if (!canSendPersonKey()) {
      session.store.setState({ error: "Open the Orbyn desktop app to open files outside." });
      return;
    }
    if (!canOpenOutside) {
      session.store.setState({ error: "This checkout is unavailable." });
      return;
    }
    pending.current?.abort();
    const controller = new AbortController();
    pending.current = controller;
    const { signal } = controller;
    const version = session.store.getState().version;
    try {
      const [, editors] = await Promise.all([
        verifyCheckout(signal, version),
        options.reveal ? Promise.resolve([]) : api.editors(signal),
      ]);
      if (signal.aborted) return;
      if (options.reveal) {
        await openCheckoutOutside(root, { path, reveal: true }, signal);
        return;
      }
      const editor = primaryEditor(editors, useUi.getState().preferredEditor);
      if (!editor) throw new Error("No external editor is installed.");
      const body: OpenCheckoutFileOutside = {
        path,
        editor: editor.id,
        ...(options.line ? { line: options.line, ...(options.column ? { column: options.column } : {}) } : {}),
      };
      await openCheckoutOutside(root, body, signal);
    } catch (failure) {
      if (!signal.aborted) session.store.setState({ error: errorText(failure) });
    }
  }

  return {
    target,
    running: !!target && !!thread?.active_run,
    canOpenOutside,
    revealLabel,
    attach: (path, selection) => void attachToChat(path, selection),
    sendSelectionToChat: (path, selection) => void attachToChat(path, selection),
    outside: (path, position) => void openOutside(path, { line: position?.line, column: position?.column }),
    reveal: (path) => void openOutside(path, { reveal: true }),
  };
}
