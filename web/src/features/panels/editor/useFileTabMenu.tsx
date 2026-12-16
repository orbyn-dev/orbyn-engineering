import { Copy, Paperclip, Pencil, X } from "lucide-react";
import { api } from "../../../api/client";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { chipId, fileExcerpt, languageForPath } from "../../../product/composer/composerContext";
import { savedContents, sessionOfTab, useEditorSessions } from "./editorSessions";
import { launchableEditors, primaryEditor } from "../../../product/composer/editorPreferences";
import { navigate } from "../../../product/state/route";
import { parseFileTab, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import type { MenuItem } from "../../../ui/Menu";
import { threadPathOf, useExplorer } from "../../workspace";

/**
 * The ⋯ menu of an open file (editor-tab-menu): the path in two forms, the file in an outside editor (the picker of
 * installed ones, the favourite marked) and Close tab. Reveal in the left bar is not here: the left bar has no way to
 * be told to show a file yet. `repoName` is the repository's own name when the tab names one of a multi-repository
 * thread, which is also the name of its worktree inside the thread's task folder; the primary repository's tab names it
 * too, while its reads and writes stay the thread's own.
 */
export function useFileTabMenu(threadId: string, tab: string | null, close: () => void, closeKey?: string, repoName?: string): MenuItem[] | null {
  const target = tab ? parseFileTab(tab) : null;
  const editors = useAsync("editors", (signal) => api.editors(signal), {
    enabled: target?.kind === "thread" || target?.kind === "explorer",
  });
  const preferred = useUi((state) => state.preferredEditor);
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd ?? "");
  const worktree = useExplorer((state) => (target?.kind === "explorer" ? state.worktrees[target.projectId]?.data?.worktrees.find((one) => one.id === target.worktreeId) : undefined));
  const pushToast = useUi((state) => state.pushToast);
  // What the editor holds, for the two items that read the file: only a file open in the editor has any.
  const held = useEditorSessions((state) => (tab ? sessionOfTab(state.sessions, threadId, cwd, tab) : undefined));
  const closeItem: MenuItem = { label: "Close tab", icon: <X size={14} aria-hidden />, shortcut: closeKey, onSelect: close };
  if (!target) return null;
  if (target.kind === "worktree" || target.kind === "issue" || target.kind === "attachment") return [closeItem];
  const relative = target.path;
  // A repository's worktree is `<task folder>/<name>` (docs/multi-repo.md), so once the panel has read that repository the
  // absolute path is known too. Its repo-relative path still goes to the outside editor with the `repo_id` of another
  // repository; the primary repository's tab sends none, as the thread's own does.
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
  // The thread's own file is named relative to its folder, a thread file by its tab (its repository's when it names one) and an explorer file by the worktree it is in.
  const own = target.kind === "thread" ? target.path : worktree ? threadPathOf(worktree.path, cwd, target.path) : null;
  const list = editors.data ?? [];
  const primary = primaryEditor(list, preferred);
  const open = async (id: string, remember: boolean) => {
    if (own === null) return;
    try {
      await api.openInEditor(threadId, { path: own, editor: id, ...(wireRepoId === undefined ? {} : { repo_id: wireRepoId }) });
      // Choosing another editor here opens the file in it once; the favourite stays.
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
    ...(held
      ? [
          {
            label: "Copy contents",
            icon: <Copy size={14} aria-hidden />,
            separatorBefore: true,
            onSelect: () =>
              void (navigator.clipboard
                ? navigator.clipboard.writeText(savedContents(held)).then(
                    () => pushToast("Contents copied"),
                    (failure: unknown) => pushToast(`Couldn't copy. ${failure instanceof Error && failure.message ? failure.message : "The clipboard is unavailable."}`),
                  )
                : pushToast("Couldn't copy. The clipboard is unavailable.")),
          },
          {
            label: "Add file to message",
            icon: <Paperclip size={14} aria-hidden />,
            // A repository's chip names its repository: before the panel has read the name, a path alone would read as the thread's own file.
            ...(named && repoName === undefined ? { disabled: true, title: "The repository hasn't been read yet." } : {}),
            onSelect: () => {
              useComposerChips.getState().add(threadId, {
                id: chipId(),
                kind: "file",
                path: held.path,
                line: held.line,
                excerpt: fileExcerpt(held.saved, held.line),
                language: languageForPath(held.path),
                ...(wireRepoId === undefined ? {} : { repoId: wireRepoId }),
                ...(repoName === undefined ? {} : { repoName }),
              });
              pushToast("File added to your message");
            },
          },
        ]
      : []),
    ...(own !== null && primary
      ? [{ label: "Open in an outside editor", icon: <Pencil size={14} aria-hidden />, separatorBefore: true, children: picker }]
      : []),
    { ...closeItem, separatorBefore: true },
  ];
}

/** A file's items first, then the tab's own menu whole (Close tab appears once, from the tab's menu when it has one). */
export function withFileItems(file: MenuItem[] | null, tab: MenuItem[]): MenuItem[] {
  if (!file) return tab;
  const close = file.filter((item) => item.label === "Close tab");
  return [
    ...file.filter((item) => item.label !== "Close tab"),
    ...(tab.some((item) => item.label === "Close tab") ? [] : close),
    ...tab.map((item, at) => (at === 0 ? { ...item, separatorBefore: true } : item)),
  ];
}
