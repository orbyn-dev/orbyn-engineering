import type { FileContent } from "../../../api/types";
import type { TaskFolder } from "../../../generated/TaskFolder";
import { remapReviewChips } from "../../../product/composer/annotationRemap";
import { taskCheckout } from "../../../product/projects/taskCheckout";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { noteFilesChanged } from "../../../product/state/fileTabRefresh";
import { useWorkspace } from "../../../product/state/workspace";
import { threadPathOf } from "../../workspace";
import type { CodeRoot } from "../api";

const slash = (path: string) => path.replaceAll("\\", "/").replace(/\/+$/, "");
const checking = new Map<string, Promise<TaskFolder | null>>();

// Share only an in-flight lookup. Consecutive saves subscribe in write order,
// so the second remap sees the revision produced by the first one.
function checkFolder(id: string) {
  const request = import("../../repos")
    .then(({ reposApi }) => reposApi().taskFolder(id, AbortSignal.timeout(5000)))
    .finally(() => checking.delete(id));
  checking.set(id, request);
  return request;
}

/** Code owns the saved snapshot, even when the editor has newer, unsaved typing. */
export async function noteCodeSave(root: CodeRoot, previous: FileContent | undefined, saved: FileContent) {
  const { projectId, worktreePath } = root;
  if (!worktreePath) return;
  const repoId = root.repoId === projectId ? undefined : root.repoId;
  noteFilesChanged([saved.path], { projectId, cwd: worktreePath, repoId });
  if (!previous?.revision || !saved.revision || saved.revision === previous.revision ||
      previous.path !== saved.path || previous.truncated || previous.binary || saved.truncated || saved.binary) return;

  const { chips } = useComposerChips.getState();
  const checks: Promise<void>[] = [];
  for (const id in chips) {
    if (!chips[id]?.length) continue;
    const thread = useWorkspace.getState().threads[id];
    if (!thread?.cwd || thread.project_id !== projectId || thread.scratch || thread.project_removed) continue;
    const cwd = thread.cwd;
    const task = slash(worktreePath).startsWith(slash(cwd) + "/");
    const path = task ? saved.path : threadPathOf(worktreePath, cwd, saved.path);
    if (!path || (repoId && !task)) continue;
    const pending = task && checking.get(id);
    if (!chips[id]?.some(chip => chip.kind === "review" && chip.path === path && chip.repoId === repoId &&
      chip.sourceCwd === cwd && (pending || chip.sourceRevision === previous.revision))) continue;

    const remap = () => useComposerChips.setState(state => {
      const current = state.chips[id];
      if (!current?.length) return state;
      const next = remapReviewChips(current, {
        cwd, path, repoId, fromRevision: previous.revision, toRevision: saved.revision,
        // Match the read-only viewer's line boundaries without changing the saved bytes.
        before: previous.content.replace(/\r\n?/g, "\n"),
        after: saved.content.replace(/\r\n?/g, "\n"),
      });
      return next === current ? state : { chips: { ...state.chips, [id]: next } };
    });
    if (!task) {
      remap();
      continue;
    }
    // A display label cannot prove which sibling worktree owns a task file.
    checks.push((pending || checkFolder(id)).then(folder => {
      const checkout = taskCheckout(folder, cwd, repoId ?? projectId);
      const current = useWorkspace.getState().threads[id];
      if (checkout && slash(checkout.path) === slash(worktreePath) &&
          current?.cwd === cwd && current.project_id === projectId && !current.project_removed) remap();
    }));
  }
  if (checks.length) await Promise.all(checks);
}
