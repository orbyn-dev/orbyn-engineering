import { isDirty, useEditorSessions, type EditorSession } from "./editorSessions";

const normalized = (path: string) => {
  const clean = path.replaceAll("\\", "/").replace(/\/+$/, "");
  return /^(?:[a-z]:|\/\/)/i.test(clean) ? clean.toLowerCase() : clean;
};

export function affectedEdits(roots: readonly string[], sessions: Record<string, EditorSession>) {
  const folders = roots.map(normalized).filter(Boolean);
  const files = new Set<string>();
  for (const session of Object.values(sessions)) {
    if (!session.saving && !isDirty(session)) continue;
    const cwd = normalized(session.cwd);
    const file = normalized([session.cwd, session.repoName, session.path].filter(Boolean).join("/"));
    const affected = folders.some((root) => !cwd || cwd === root || cwd.startsWith(root + "/")
      || file.startsWith(root + "/") || (!!session.repoId && !session.repoName && root.startsWith(cwd + "/")));
    if (affected) files.add([session.cwd, session.repoName, session.path].filter(Boolean).join("/"));
  }
  return [...files];
}

/** Include inactive tabs and other threads. Read again at confirmation, even before React has repainted. */
export function useWorktreeEdits(roots: readonly string[]) {
  const sessions = useEditorSessions((state) => state.sessions);
  return {
    files: affectedEdits(roots, sessions),
    blockedNow: () => affectedEdits(roots, useEditorSessions.getState().sessions).length > 0,
  };
}
