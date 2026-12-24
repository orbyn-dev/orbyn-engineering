import { create } from "zustand";
import { toFailure } from "../../../lib/useAsync";
import { saveThreadFile } from "../api";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { remapReviewChips } from "../../../product/composer/annotationRemap";
import { registerDirtyBuffer, unregisterDirtyBuffer } from "../../../product/state/navigation/codeBufferBridge";
import { useWorkspace } from "../../../product/state/workspace";
import { matchingThreadWorktreeId } from "../files/openInEditor";
import { saveFailureReason, toLF, withEol, type Eol } from "./editorModel";

/**
 * What an open file holds for the header and the tab strip: the text being edited, the text last saved and the revision
 * the edit started from. It lives here, not in the editor, so a tab that is switched away from and back keeps its edits.
 * A session belongs to one thread's checkout and one path: it is found by those, never by a tab id alone (a thread file's
 * tab id names no thread), and it saves into the thread it came from.
 */
export interface EditorSession {
  key: string;
  threadId: string;
  cwd: string;
  path: string;
  /** Another repository of a multi-repository thread, whose worktree holds `path`; absent for the thread's own checkout, which sends no `repo_id`. */
  repoId?: string;
  repoName?: string;
  /** The line a link named when the file was opened: the line Add file to message carries. */
  line: number | null;
  /** The tabs showing this file, so the strip can mark them. */
  tabs: string[];
  /** The text as the editor holds it, with every line break a line feed. */
  text: string;
  saved: string;
  /** The file's own line ending, put back when it is written. */
  eol: Eol;
  /** The file used more than one line ending: saving writes them all as `eol`, after asking. */
  mixed: boolean;
  /** The revision the edit started from; null when the file does not exist (yet). */
  revision: string | null;
  saving: boolean;
  /** Why the last save did not happen, shown over the code. */
  trouble: Trouble | null;
}

type Trouble = { kind: "error"; reason: string } | { kind: "conflict"; revision: string | null } | { kind: "endings" } | { kind: "untrusted"; reason: string };

interface Store {
  sessions: Record<string, EditorSession>;
  /** Tabs whose file cannot be written here (another worktree, a locked one, a file that is not text): the header says Read-only. */
  locked: Record<string, true>;
  lock(threadId: string, tabId: string, on: boolean): void;
  put(session: EditorSession): void;
  patch(key: string, patch: Partial<EditorSession>): void;
  drop(key: string): void;
}

/** One file of one checkout; another repository's file of the same path is another key, and the key of the thread's own file is what it always was. */
export const fileKey = (threadId: string, cwd: string, path: string, repoId?: string) => JSON.stringify(repoId === undefined ? [threadId, cwd, path] : [threadId, cwd, path, repoId]);
const lockKey = (threadId: string, tabId: string) => JSON.stringify([threadId, tabId]);

export const useEditorSessions = create<Store>((set) => ({
  sessions: {},
  locked: {},
  lock: (threadId, tabId, on) =>
    set((state) => {
      const key = lockKey(threadId, tabId);
      if (on === (key in state.locked)) return state;
      const { [key]: _gone, ...rest } = state.locked;
      return { locked: on ? { ...state.locked, [key]: true } : rest };
    }),
  put: (session) => set((state) => ({ sessions: { ...state.sessions, [session.key]: session } })),
  patch: (key, patch) =>
    set((state) => {
      const current = state.sessions[key];
      return current ? { sessions: { ...state.sessions, [key]: { ...current, ...patch } } } : state;
    }),
  drop: (key) =>
    set((state) => {
      if (!(key in state.sessions)) return state;
      const { [key]: _gone, ...rest } = state.sessions;
      return { sessions: rest };
    }),
}));

export const isDirty = (session: EditorSession | undefined): boolean => session !== undefined && session.text !== session.saved;

/** The session a tab of this thread's checkout shows, if any. */
export const sessionOfTab = (sessions: Record<string, EditorSession>, threadId: string, cwd: string, tabId: string): EditorSession | undefined =>
  Object.values(sessions).find((session) => session.threadId === threadId && session.cwd === cwd && session.tabs.includes(tabId));

export const isLocked = (locked: Record<string, true>, threadId: string, tabId: string) => lockKey(threadId, tabId) in locked;

/** The file as it is on disk: the saved text with its own line ending. */
export const savedContents = (session: EditorSession) => withEol(session.saved, session.eol);

const writing = new Set<string>();

/**
 * Writes a session's text through the service's write route, which checks the path and writes only if the file is still
 * what this edit started from, into the thread the session came from. A refusal keeps the text and says why in the
 * session. `against` replaces the revision to start from (Keep mine: the disk's own, so the save overwrites it).
 */
export async function saveSession(key: string, against?: string | null, endingsOk = false): Promise<boolean> {
  const { sessions, patch } = useEditorSessions.getState();
  const current = sessions[key];
  if (!current || !isDirty(current)) return true;
  const { locked } = useEditorSessions.getState();
  // A worktree found to be locked after the edit began is never written to.
  if (current.tabs.some((tab) => isLocked(locked, current.threadId, tab))) {
    patch(key, { trouble: { kind: "error", reason: "The worktree is locked." } });
    return false;
  }
  if (current.mixed && !endingsOk) {
    patch(key, { trouble: { kind: "endings" } });
    return false;
  }
  if (writing.has(key)) return false;
  writing.add(key);
  patch(key, { saving: true, trouble: null });
  const sent = current.text;
  try {
    const written = await saveThreadFile(current.threadId, { path: current.path, content: withEol(sent, current.eol), base_revision: against === undefined ? current.revision : against, ...(current.repoId === undefined ? {} : { repo_id: current.repoId }) });
    const before = current.saved;
    patch(key, { saved: sent, revision: written.revision, saving: false, mixed: false });
    // Comments on this file follow their text to the new revision, or are marked out of date when it is gone. A comment
    // names its repository, so another repository's file with the same path never moves the primary's and the reverse.
    if (current.revision && written.revision !== current.revision) {
      const { chips, update } = useComposerChips.getState();
      const where = { cwd: current.cwd, path: current.path, fromRevision: current.revision, toRevision: written.revision, before, after: sent,
        ...(current.repoId === undefined ? {} : { repoId: current.repoId }) };
      const mine = chips[current.threadId] ?? [];
      remapReviewChips(mine, where).forEach((chip, at) => { if (chip !== mine[at]) update(current.threadId, chip); });
    }
    return true;
  } catch (failure) {
    const known = toFailure(failure);
    const there = known.code === "file_conflict" ? (known.detail as { revision?: string | null } | undefined)?.revision : undefined;
    // `repo_untrusted` is a 409 too, but the file did not change: the repository is not trusted.
    const trouble: Trouble =
      known.status === 409 && known.code === "repo_untrusted"
        ? { kind: "untrusted", reason: known.message }
        : known.status === 409 && there === null
        ? { kind: "error", reason: "The file was deleted." }
        : known.status === 409
          ? { kind: "conflict", revision: there ?? null }
          : { kind: "error", reason: saveFailureReason(known) ?? known.message };
    patch(key, { saving: false, trouble });
    return false;
  } finally {
    writing.delete(key);
  }
}

// Sync dirty/saving panel editor sessions into the shared buffer bridge so beforeunload and CodeQuitGuard protect them.
const registeredBridgeIds = new Set<string>();
const bridgeIdFor = (key: string) => `file-editor:${key}`;

function syncSessionsToBridge(sessions: Record<string, EditorSession>) {
  const activeIds = new Set<string>();
  const threads = useWorkspace.getState().threads;
  for (const session of Object.values(sessions)) {
    if (!isDirty(session) && !session.saving) continue;
    const id = bridgeIdFor(session.key);
    activeIds.add(id);
    registeredBridgeIds.add(id);
    const projectId = threads[session.threadId]?.project_id ?? "";
    const worktreePath = session.repoId && session.repoName && session.cwd
      ? `${session.cwd.replace(/[\\/]+$/, "")}/${session.repoName}`
      : session.cwd;
    const worktreeId =
      projectId && worktreePath
        ? matchingThreadWorktreeId(projectId, session.threadId, worktreePath, session.repoId)
        : undefined;
    registerDirtyBuffer({
      id,
      source: "file-editor",
      projectId,
      repoId: session.repoId,
      ...(worktreeId ? { worktreeId } : {}),
      worktreePath,
      path: session.path,
      text: withEol(session.text, session.eol),
      saved: withEol(session.saved, session.eol),
      revision: session.revision,
      saving: session.saving,
      save: () => saveSession(session.key),
      discard: () => {
        const current = useEditorSessions.getState().sessions[session.key];
        if (current) useEditorSessions.getState().patch(session.key, { text: current.saved, trouble: null });
      },
      restore: (snapshot) => {
        const current = useEditorSessions.getState().sessions[session.key];
        if (current) {
          useEditorSessions.getState().patch(session.key, {
            text: toLF(snapshot.text),
            saved: toLF(snapshot.saved),
            revision: snapshot.revision,
          });
        }
      },
    });
  }
  for (const id of [...registeredBridgeIds]) {
    if (!activeIds.has(id)) {
      registeredBridgeIds.delete(id);
      unregisterDirtyBuffer(id);
    }
  }
}

useEditorSessions.subscribe((state) => {
  syncSessionsToBridge(state.sessions);
});

