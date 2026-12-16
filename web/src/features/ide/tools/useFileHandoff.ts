import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../../../api/client";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { chipId, languageForPath } from "../../../product/composer/composerContext";
import { primaryEditor } from "../../../product/composer/editorPreferences";
import { taskCheckout } from "../../../product/projects/taskCheckout";
import { reposApi } from "../../repos";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { codeRoots, type CodeRoot } from "../api";
import { useIdeMode } from "../ideModeStore";
import { errorText, type CodeSession } from "../session/codeSession";

type Selection = { line: number; end: number; text: string };
export type FileHandoff = {
  target?: string;
  running?: boolean;
  attach(path: string, selection?: Selection): void;
  outside(path: string): void;
};

/** Membership alone can include a thread rooted in a subfolder. Its relative paths differ. */
type Task = { thread: string; cwd: string; repo: string; name: string; path: string };
const slash = (path: string) => path.startsWith("/") ? path : path.replaceAll("\\", "/");

async function verifyTask(thread: string, cwd: string, repo: string, signal: AbortSignal): Promise<Task | undefined> {
  const checkout = taskCheckout(await reposApi().taskFolder(thread, signal), cwd, repo);
  if (checkout) return { thread, cwd, repo, ...checkout };
}

export function matchingChat(root: CodeRoot, row: ExplorerWorktree, task?: Task) {
  const route = parseRoute(window.location.hash);
  const thread = route.name === "thread" ? useWorkspace.getState().threads[route.id] : undefined;
  if (!thread || thread.project_id !== root.projectId || thread.scratch ||
      thread.lifecycle?.archived_at || thread.project_removed || row.id !== root.worktreeId ||
      row.checkout_revision !== root.revision) return;
  if (!root.repoId && thread.cwd === row.path && row.threads.some(item => item.id === thread.id)) return thread.id;
  if (!row.is_main && task?.thread === thread.id && task.cwd === thread.cwd && task.repo === (root.repoId ?? root.projectId)
      && slash(task.path) === slash(row.path)) return thread.id;
}

export function useFileHandoff(session: CodeSession, row: ExplorerWorktree): FileHandoff {
  const { root } = session;
  const route = parseRoute(window.location.hash);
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
    void verifyTask(id, cwd, repo, ctrl.signal).catch(() => undefined).then(task => {
      if (!ctrl.signal.aborted) setProof({ row, task });
    });
    return () => ctrl.abort();
  }, [id, cwd, thread?.project_id, root.projectId, repo, row]);
  const target = matchingChat(root, row, task);
  const pending = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => pending.current?.abort(), [session, target]);

  async function perform(path: string, outside: boolean, selection?: Selection) {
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
      const [roots, editors, verified] = await Promise.all([
        codeRoots(root.projectId, root.repoId, signal),
        outside ? api.editors(signal) : Promise.resolve([]),
        task ? verifyTask(target, task.cwd, repo, signal) : undefined,
      ]);
      if (signal.aborted) return;
      const fresh = roots.worktrees.find(item => item.id === root.worktreeId);
      if (!fresh || roots.project_id !== root.projectId || version !== session.store.getState().version ||
          fresh.path !== row.path || verified?.name !== task?.name || matchingChat(root, fresh, verified) !== target) throw new Error(mismatch);
      if (outside) {
        const editor = primaryEditor(editors, useUi.getState().preferredEditor);
        if (!editor) throw new Error("No outside editor is installed.");
        await api.openInEditor(target, { path, editor: editor.id, ...(root.repoId ? { repo_id: root.repoId } : {}) });
        return;
      }
      useComposerChips.getState().add(target, {
        id: chipId(), kind: "file", path, repoId: root.repoId, repoName: verified?.name, language: languageForPath(path),
        line: selection?.line ?? null, endLine: selection?.end, excerpt: selection?.text ?? null,
      });
      void useIdeMode.getState().setMode("ade");
    } catch (failure) {
      if (!signal.aborted) session.store.setState({ error: errorText(failure) });
    }
  }
  return { target, running: !!target && !!thread?.active_run, attach: (path, selection) => void perform(path, false, selection), outside: path => void perform(path, true) };
}
