import { Copy, Pencil, X } from "lucide-react";
import { api } from "../../../../api/client";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { launchableEditors, primaryEditor } from "../../../../product/composer/editorPreferences";
import { navigate } from "../../../../product/state/route";
import { parseFileTab, useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import type { MenuItem } from "../../../../ui/Menu";
import { threadPathOf, useExplorer } from "../../../workspace";

/** Context menu items for a read-only panel file tab: Copy path, Copy relative path, Open in External Editor, Close tab. */
export function useFileTabMenu(
  threadId: string,
  tab: string | null,
  close: () => void,
  closeKey?: string,
  repoName?: string,
): MenuItem[] | null {
  const target = tab ? parseFileTab(tab) : null;
  const editors = useAsync("editors", (signal) => api.editors(signal), {
    enabled: target?.kind === "thread" || target?.kind === "explorer",
  });
  const preferred = useUi((state) => state.preferredEditor);
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd ?? "");
  const worktree = useExplorer((state) =>
    target?.kind === "explorer"
      ? state.worktrees[target.projectId]?.data?.worktrees.find((one) => one.id === target.worktreeId)
      : undefined,
  );
  const pushToast = useUi((state) => state.pushToast);
  const closeItem: MenuItem = { label: "Close tab", icon: <X size={14} aria-hidden />, shortcut: closeKey, onSelect: close };
  if (!target) return null;
  if (target.kind === "worktree" || target.kind === "issue" || target.kind === "attachment") return [closeItem];
  const relative = target.path;
  const repoId = target.kind === "thread" ? target.repoId : undefined;
  const named = repoId !== undefined;
  const foreign = named && (target.kind !== "thread" || target.primary !== true);
  const wireRepoId = foreign ? repoId : undefined;
  const root =
    target.kind === "thread"
      ? named
        ? cwd && repoName
          ? `${cwd.replace(/[\\/]+$/, "")}/${repoName}`
          : ""
        : cwd
      : (worktree?.path ?? "");
  const absolute = root ? `${root.replace(/\/$/, "")}/${relative}` : null;
  const copy = (text: string, done: string) =>
    navigator.clipboard?.writeText(text).then(
      () => pushToast(done),
      () => pushToast("Couldn't copy the path"),
    );
  const own = target.kind === "thread" ? target.path : worktree ? threadPathOf(worktree.path, cwd, target.path) : null;
  const list = editors.data ?? [];
  const primary = primaryEditor(list, preferred);
  const open = async (id: string, remember: boolean) => {
    if (own === null) return;
    try {
      await api.openInEditor(threadId, { path: own, editor: id, ...(wireRepoId === undefined ? {} : { repo_id: wireRepoId }) });
      if (remember) useUi.getState().setPrefs({ preferredEditor: id });
    } catch (failure) {
      pushToast(`Couldn't open it. ${toFailure(failure).message}`);
    }
  };
  const picker: MenuItem[] = [
    ...launchableEditors(list).map((editor) => ({
      label: editor.name,
      selected: editor.id === primary?.id,
      ...(editor.id === primary?.id ? { shortcut: "Favourite" } : {}),
      onSelect: () => void open(editor.id, false),
    })),
    { label: "Choose favourite in Settings…", separatorBefore: true, onSelect: () => navigate({ name: "settings", section: "general" }) },
  ];
  return [
    { label: "Copy path", icon: <Copy size={14} aria-hidden />, disabled: absolute === null, onSelect: () => absolute && void copy(absolute, "Path copied") },
    { label: "Copy relative path", icon: <Copy size={14} aria-hidden />, onSelect: () => void copy(relative, "Path copied") },
    ...(own !== null && primary
      ? [{ label: "Open in External Editor", icon: <Pencil size={14} aria-hidden />, separatorBefore: true, children: picker }]
      : []),
    { ...closeItem, separatorBefore: true },
  ];
}

/** A file's items first, then the tab's own menu whole (Close tab appears once). */
export function withFileItems(file: MenuItem[] | null, tab: MenuItem[]): MenuItem[] {
  if (!file) return tab;
  const close = file.filter((item) => item.label === "Close tab");
  return [
    ...file.filter((item) => item.label !== "Close tab"),
    ...(tab.some((item) => item.label === "Close tab") ? [] : close),
    ...tab.map((item, at) => (at === 0 ? { ...item, separatorBefore: true } : item)),
  ];
}
