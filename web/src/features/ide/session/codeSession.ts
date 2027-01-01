import {
  forget,
  forgetReconnectDrafts,
  hasEdits,
  previousView,
  saveView,
  stageForgetReconnectDrafts,
  stageReconnectDrafts,
  takeReconnectDrafts,
  unavailableDraft,
  type ReconnectDraftMap,
  type SavedTab,
} from "./codeRecovery";
import { createStore } from "zustand/vanilla";
import type { FileContent } from "../../../api/types";
import type { FileDiff } from "../../../generated/FileDiff";
import { checkoutApi, type CodeRoot } from "../api";

import {
  applyStagedBufferToFile,
  clearStagedBufferForRoot,
  hasExternalDirtyBuffers,
  hasStagedBufferForRoot,
  resolveDirectoryOpen,
  resolveStagedOnDirtyDoc,
} from "./codeBufferBridge";
import { noteCodeSave } from "./noteCodeSave";
import { orphanedDrafts, preserveOrphanedSession } from "./orphanedDrafts";
import { rootKey, type ConflictKind, type Document, type Point, type Tool } from "./codeTypes";
export { rootKey, type ConflictKind, type Document, type Point, type Tool };

export const dirty = hasEdits;
export const hasConflict = (doc: Document): boolean => Boolean(doc.conflict || doc.conflictKind);

const MAX_CLOSED_TABS = 20;
const MAX_SESSIONS = 12;

function isNotFoundError(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  if ("status" in error && error.status === 404) return true;
  if ("code" in error && (error.code === "not_found" || error.code === "file_missing" || error.code === "http_404")) {
    return true;
  }
  return false;
}

function isDeletedConflict(error: unknown): boolean {
  if (isNotFoundError(error)) return true;
  if (
    error &&
    typeof error === "object" &&
    "code" in error &&
    error.code === "file_conflict" &&
    "detail" in error &&
    error.detail &&
    typeof error.detail === "object" &&
    "revision" in error.detail &&
    error.detail.revision === null
  ) {
    return true;
  }
  return false;
}

function recover(tab: SavedTab, file?: FileContent): Document | null {
  if (!file || file.path !== tab.path || file.binary || file.truncated) {
    if (tab.text === undefined || tab.base === undefined) return null;
    return {
      file: { path: tab.path, content: "", revision: "", size: 0, max_bytes: 0,
        read_only: true, binary: false, truncated: false },
      text: tab.text, pinned: true, jump: tab.point, recoveryBase: tab.base,
    };
  }
  const text = tab.text ?? file.content;
  const changed = Boolean(tab.base) && tab.base !== file.revision && text !== file.content;
  return {
    file,
    text,
    pinned: true,
    jump: tab.point,
    conflict: changed ? file : undefined,
    conflictKind: changed ? "changed_on_disk" : undefined,
    recoveryBase: changed ? tab.base : undefined,
  };
}

export const nameOf = (path: string) => path.split("/").pop() || path;
export const parentDirOf = (path: string): string => {
  const idx = path.lastIndexOf("/");
  return idx > 0 ? path.slice(0, idx) : "";
};
export const errorText = (error: unknown) => error instanceof Error ? error.message : "Could not complete this action.";

type Jump = Point & { revealEditor?(): boolean };

interface Session {
  docs: Document[];
  closedTabs: string[];
  active: string | null;
  second: string | null;
  tool: Tool | null;
  terminal: boolean;
  terminalId?: string;
  width: number;
  version: number;
  error: string;
  loading: string;
  diff: FileDiff | null;
  expanded: string[];
  query: string;
  recoveryLimited: boolean;
}

let reconnectHandoffActive = false;

function createSession(root: CodeRoot) {
  const api = checkoutApi(root);
  const store = createStore<Session>(() => ({
    recoveryLimited: false, docs: [], closedTabs: [], active: null, second: null, tool: "Explorer", terminal: false,
    width: 252, version: 0, error: "", loading: "", diff: null, expanded: [], query: "",
  }));
  const { getState: get, setState: set } = store;
  const find = (path: string) => get().docs.find(doc => doc.file.path === path);
  const update = (path: string, patch: Partial<Document>) => {
    reconnectHandoffActive = false;
    set(s => ({ docs: s.docs.map(doc => doc.file.path === path ? { ...doc, ...patch } : doc) }));
  };
  let read: AbortController | undefined;
  let selection = 0;
  let disposed = false;
  const tabClosedListeners = new Set<(path: string | null) => void>();

  // Apply a link's pane change with the successful selection before the editor can consume focus.
  const panes = (jump?: Jump) => jump?.revealEditor?.() ? { tool: null, terminal: false } : {};

  function select(path: string, jump?: Jump) {
    selection++;
    read?.abort();
    const { second, active } = get();
    set({ ...panes(jump), active: path, diff: null, loading: "", error: "", second: second === path ? active : second });
  }

  const canExpand = (doc: Document) => doc.file.truncated && !dirty(doc) && !doc.saving && !hasConflict(doc);
  async function open(path: string, pin = false, jump?: Jump, full = false) {
    reconnectHandoffActive = false;
    const folderPrefixes = resolveDirectoryOpen(root, path);
    if (folderPrefixes !== null) {
      selection++;
      read?.abort();
      set({
        tool: "Explorer",
        diff: null,
        loading: "",
        error: "",
        expanded: [...new Set([...get().expanded, ...folderPrefixes])],
      });
      return;
    }
    // Only wait for this path's recovery, never unrelated slow checkouts.
    const intent = ++selection;
    if (unread.has(path)) {
      read?.abort();
      await reopen(path);
      if (intent !== selection) return;
    }
    const previous = find(path);
    const retry = previous && unavailableDraft(previous);
    if (previous && !retry && !(full && canExpand(previous))) {
      if (dirty(previous) || previous.saving) {
        const stagedError = resolveStagedOnDirtyDoc(root, previous);
        update(path, { pinned: previous.pinned || pin, ...(jump ? { jump } : {}) });
        select(path, jump);
        if (stagedError) set({ error: stagedError });
        return;
      }
      if (!hasStagedBufferForRoot(root, path)) {
        update(path, { pinned: previous.pinned || pin, ...(jump ? { jump } : {}) });
        select(path, jump);
        return;
      }
    }
    read?.abort();
    const request = new AbortController();
    read = request;
    set({ loading: path, error: "", diff: null });
    try {
      const file = await api.read(path, request.signal, full || !!retry);
      if (request.signal.aborted || disposed) return;
      // Guard.clean can return a canonical spelling different from the link; keep edits/conflicts that arrived mid-read.
      const current = find(file.path);
      if (current && !(full && canExpand(current))) {
        const recovered = unavailableDraft(current)
          ? recover({ path: file.path, text: current.text, base: current.recoveryBase, point: current.jump }, file)
          : null;
        const stagedError = dirty(current) || current.saving ? resolveStagedOnDirtyDoc(root, current) : null;
        const staged = !recovered && !dirty(current) && !current.saving ? applyStagedBufferToFile(root, file) : null;
        update(file.path, {
          ...(staged ? { file, ...staged } : recovered ?? {}),
          pinned: current.pinned || pin,
          ...(jump ? { jump } : {}),
        });
        select(file.path, recovered && unavailableDraft(recovered) ? undefined : jump);
        if (stagedError) set({ error: stagedError });
        else if (recovered && unavailableDraft(recovered)) set({ error: "Still unavailable. Your recovered draft is read-only." });
        return;
      }
      const { docs, second, closedTabs } = get();
      const kept = docs.filter(doc => doc.file.path !== file.path &&
        (doc.pinned || dirty(doc) || doc.saving || hasConflict(doc) || doc.file.path === second));
      const staged = applyStagedBufferToFile(root, file);
      const parts = file.path.split("/");
      const parents = parts.slice(1).map((_, i) => parts.slice(0, i + 1).join("/"));
      set({
        docs: [...kept, { file, pinned: pin || !!current?.pinned, text: file.content, jump: jump ?? current?.jump, ...(staged ?? {}) }],
        closedTabs: closedTabs.filter(item => item !== file.path),
        ...panes(jump), active: file.path, loading: "", expanded: [...new Set([...get().expanded, ...parents])],
      });
    } catch (error) {
      if (!request.signal.aborted && !disposed) {
        clearStagedBufferForRoot(root, path);
        set({ error: errorText(error), loading: "" });
      }
    }
  }

  function close(path: string, recordClosed = true) {
    reconnectHandoffActive = false;
    selection++;
    const { docs, active, second, closedTabs } = get();
    const existed = docs.some(doc => doc.file.path === path);
    const remaining = docs.filter(doc => doc.file.path !== path);
    const next = active === path ? remaining.at(-1)?.file.path ?? null : active;
    const nextClosed = recordClosed && existed
      ? [...closedTabs.filter(item => item !== path), path].slice(-MAX_CLOSED_TABS)
      : closedTabs.filter(item => item !== path);
    positions.delete(path);
    set({
      docs: remaining,
      closedTabs: nextClosed,
      active: next,
      second: second === path || second === next ? null : second,
    });
    for (const listener of tabClosedListeners) listener(path);
  }

  async function reopenClosed() {
    const stack = [...get().closedTabs];
    while (stack.length > 0) {
      const target = stack.pop()!;
      if (!find(target)) {
        set({ closedTabs: stack });
        await open(target, true);
        return true;
      }
    }
    set({ closedTabs: [] });
    return false;
  }

  async function save(path: string, base?: string | null) {
    const doc = find(path);
    if (disposed || !doc || doc.saving || doc.file.read_only || doc.file.binary || doc.file.truncated) return false;
    if (hasConflict(doc) && base === undefined) return false;
    update(path, { saving: true });
    set({ error: "" });
    try {
      const file = await api.save({
        path,
        content: doc.text,
        base_revision: base === undefined ? doc.file.revision : base,
      });
      // Only the snapshot actually replaced by this write can anchor an annotation.
      const previous = base === undefined || base === doc.file.revision ? doc.file
        : base === doc.conflict?.revision ? doc.conflict : undefined;
      // Comment verification may need a task-folder read; never block the editor or fail a committed write.
      void noteCodeSave(root, previous, file).catch(() => undefined);
      update(path, { file, saving: false, pinned: true, conflict: undefined, conflictKind: undefined, recoveryBase: undefined });
      set(s => ({ version: s.version + 1 }));
      return find(path)?.text === file.content;
    } catch (error) {
      if (isDeletedConflict(error)) {
        update(path, { conflict: undefined, conflictKind: "deleted_on_disk", saving: false });
        return false;
      }
      if (error && typeof error === "object" && "code" in error && error.code === "file_conflict") {
        try {
          const disk = await api.read(path, undefined, true);
          update(path, { conflict: disk, conflictKind: "changed_on_disk", saving: false });
          return false;
        } catch (failure) {
          if (isNotFoundError(failure)) {
            update(path, { conflict: undefined, conflictKind: "deleted_on_disk", saving: false });
            return false;
          }
          set({ error: errorText(failure) });
        }
      } else set({ error: errorText(error) });
      update(path, { saving: false });
      return false;
    }
  }

  async function saveAll() {
    const targets = get().docs
      .filter(doc => dirty(doc) && !doc.saving && !doc.file.read_only && !doc.file.binary && !doc.file.truncated && !hasConflict(doc))
      .map(doc => doc.file.path);
    let allSaved = true;
    for (const target of targets) {
      if (!await save(target)) allSaved = false;
    }
    return allSaved;
  }

  const refresh = () => set(s => ({ version: s.version + 1, diff: null, error: "" }));
  const positions = new Map<string, Point>();
  const id = rootKey(root);
  let restoreTask: Promise<void> | null = null;
  let restored = false;
  const unread = new Map<string, SavedTab>();
  // Until a read settles, the recovered text exists only in this window's saved tabs.
  // Expose it to the quit and reconnect dialogs without mounting an editable placeholder.
  const restoringDrafts = () => Array.from(unread.values(), tab => recover(tab))
    .filter((doc): doc is Document => doc !== null);
  const opening = new Map<string, Promise<void>>();
  let savedOrder: string[] = [];
  let pending: ReturnType<typeof setTimeout> | undefined;
  function persist() {
    clearTimeout(pending);
    if (!restored || disposed) return;
    const snapshot = get();
    const limited = !saveView(id, snapshot, positions, [...unread.values()]) && snapshot.docs.some(dirty);
    if (limited !== snapshot.recoveryLimited) set({ recoveryLimited: limited });
  }
  function restore() {
    if (!restoreTask && !restored) restoreTask = restoreTabs().finally(() => { restoreTask = null; });
    return restoreTask;
  }
  function reopen(path: string) {
    const tab = unread.get(path);
    if (!tab) return;
    const activeRead = opening.get(path);
    if (activeRead) return activeRead;
    const task = readSaved(tab).finally(() => opening.delete(path));
    opening.set(path, task);
    return task;
  }

  async function readSaved(tab: SavedTab) {
    const file = await api.read(tab.path, undefined, tab.text !== undefined).catch(() => undefined);
    if (disposed) return;
    const doc = recover(tab, file);
    unread.delete(tab.path);
    if (find(tab.path)) return;
    if (!doc || unavailableDraft(doc)) {
      set({ error: "Some files could not be reopened. Recovered edits are read-only. Open the file again to retry." });
    }
    if (!doc) return;
    if (doc.jump) doc.jump = { ...doc.jump, restored: true };
    // Keep the mounted editor object and its history. Reading an inactive document cannot
    // replace a newer selection, a newly opened tab, or an edit made during recovery.
    const existing = get();
    const index = savedOrder.indexOf(tab.path);
    const docs = [...existing.docs];
    const after = docs.findIndex(other => savedOrder.indexOf(other.file.path) > index);
    docs.splice(after < 0 ? docs.length : after, 0, doc);
    set({ docs, active: existing.active ?? tab.path });
  }

  async function restoreTabs() {
    if (restored || disposed) return;
    restored = true;
    const previous = previousView(id);
    const reapplied = takeReconnectDrafts(id);
    if (!previous && reapplied.length === 0) return;
    if (previous) {
      for (const tab of previous.tabs) if (!find(tab.path)) unread.set(tab.path, tab);
    }
    for (const tab of reapplied) {
      if (find(tab.path)) continue;
      const existing = unread.get(tab.path);
      unread.set(tab.path, { ...existing, ...tab, point: tab.point ?? existing?.point });
    }
    savedOrder = [...unread.keys()];
    const first = previous?.active && unread.has(previous.active) ? previous.active : savedOrder[0];
    if (previous) set({ tool: previous.tool, terminal: previous.terminal, width: previous.width });
    if (first) await reopen(first);
    const second = previous?.second && previous.second !== first ? previous.second : null;
    const secondTask = second ? Promise.resolve(reopen(second)).then(() => {
      const current = get();
      if (current.active === first && !current.second && find(second)) set({ second });
    }) : undefined;
    const rest = savedOrder.filter(path => path !== first && path !== second && unread.has(path)).map(path => reopen(path));
    await Promise.all([secondTask, ...rest]);
    savedOrder = [];
    if (reapplied.length > 0) persist();
  }
  const unsubscribe = store.subscribe((now, before) => {
    if (now.docs !== before.docs || now.active !== before.active || now.second !== before.second ||
      now.tool !== before.tool || now.terminal !== before.terminal || now.width !== before.width) {
      clearTimeout(pending);
      if (restored && !disposed) pending = setTimeout(persist, 180);
    }
  });
  function onTabClosed(listener: (path: string | null) => void) {
    tabClosedListeners.add(listener);
    return () => { tabClosedListeners.delete(listener); };
  }
  function dispose() {
    if (disposed) return;
    disposed = true;
    clearTimeout(pending);
    read?.abort();
    unsubscribe();
    unread.clear();
    opening.clear();
    positions.clear();
    for (const listener of tabClosedListeners) listener(null);
    tabClosedListeners.clear();
  }
  const hasPendingEdits = () =>
    get().docs.some(doc => dirty(doc) || doc.saving) || restoringDrafts().length > 0;
  return {
    api, root, store, find, select, update, open, close, reopenClosed, save, saveAll,
    refresh, positions, persist, restore, restoringDrafts, onTabClosed, dispose, hasPendingEdits,
  };
}
export type CodeSession = ReturnType<typeof createSession>;
const sessions = new Map<string, CodeSession>();

function evictOverflow(keepId: string) {
  if (sessions.size <= MAX_SESSIONS) return;
  for (const [key, session] of sessions) {
    if (sessions.size <= MAX_SESSIONS) break;
    if (key === keepId || session.hasPendingEdits()) continue;
    sessions.delete(key);
    session.dispose();
  }
}

/** A detached workspace keeps its buffers in this window only. No source in preferences. */
export function sessionFor(root: CodeRoot) {
  const id = rootKey(root);
  const existing = sessions.get(id);
  if (existing) {
    // Refresh recency for LRU eviction.
    sessions.delete(id);
    sessions.set(id, existing);
    return existing;
  }
  const next = createSession(root);
  sessions.set(id, next);
  evictOverflow(id);
  return next;
}

export function evictSession(rootOrId: CodeRoot | string) {
  const id = typeof rootOrId === "string" ? rootOrId : rootKey(rootOrId);
  const existing = sessions.get(id);
  if (!existing) return;
  sessions.delete(id);
  existing.dispose();
}

/** Evict orphaned sessions for closed/deleted projects so they never permanently block quit. */
export function pruneProjectSessions(validProjectIds: ReadonlySet<string>) {
  for (const [id, session] of [...sessions.entries()]) {
    if (!validProjectIds.has(session.root.projectId)) {
      if (session.hasPendingEdits()) preserveOrphanedSession(session, "project_removed");
      sessions.delete(id);
      session.dispose();
      forget(id);
    }
  }
}

/** Evict orphaned sessions for deleted worktrees (and clean sessions from superseded revisions). */
export function pruneWorktreeSessions(
  projectId: string,
  repoId: string | undefined,
  validWorktrees: ReadonlyArray<{ id: string; checkout_revision?: string }>,
) {
  const byId = new Map(validWorktrees.map(item => [item.id, item.checkout_revision]));
  for (const [id, session] of [...sessions.entries()]) {
    if (session.root.projectId !== projectId || session.root.repoId !== repoId) continue;
    if (!byId.has(session.root.worktreeId)) {
      if (session.hasPendingEdits()) preserveOrphanedSession(session, "worktree_removed");
      sessions.delete(id);
      session.dispose();
      forget(id);
      continue;
    }
    const latestRevision = byId.get(session.root.worktreeId);
    if (latestRevision && latestRevision !== session.root.revision && !session.hasPendingEdits()) {
      sessions.delete(id);
      session.dispose();
    }
  }
}

export function activeSessionCount() {
  return sessions.size;
}

export function hasUnsavedCode() {
  return orphanedDrafts().length > 0 ||
    (!reconnectHandoffActive && (pendingCodeChanges().length > 0 || hasExternalDirtyBuffers()));
}

if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", event => {
    if (!hasUnsavedCode()) return;
    event.preventDefault();
    event.returnValue = true;
  });
}

/** Keep snapshots in this window. The native process only receives a decision. */
export function pendingCodeChanges() {
  return Array.from(sessions.values()).flatMap(session => [
    ...session.store.getState().docs.filter(doc => dirty(doc) || doc.saving).map(doc => ({ session, doc, restoring: false })),
    ...session.restoringDrafts().map(doc => ({ session, doc, restoring: true })),
  ]);
}
type PendingChanges = ReturnType<typeof pendingCodeChanges>;
export type CodeExitMode = boolean | "save" | "discard" | "reconnect-reapply";

export async function prepareCodeExit(pending: PendingChanges, mode: CodeExitMode) {
  const live = pendingCodeChanges();
  if (live.some(change => change.restoring)) {
    throw new Error("Code is still restoring unsaved edits. Wait for recovery to finish and try again.");
  }
  if (live.some(({ doc }) => doc.saving)) throw new Error("A file is being saved. Wait for it to finish, then try again.");
  if (live.length !== pending.length || live.some(({ doc }, i) => pending[i]?.doc !== doc)) {
    throw new Error("The edited files changed. Review the list and try again.");
  }
  if (mode === "reconnect-reapply") {
    const drafts: ReconnectDraftMap = {};
    const touched = new Set<CodeSession>();
    for (const { session, doc } of live) {
      touched.add(session);
      const id = rootKey(session.root);
      const list = drafts[id] ?? [];
      list.push({
        path: doc.file.path,
        text: doc.text,
        base: doc.recoveryBase ?? doc.file.revision,
        point: session.positions.get(doc.file.path),
      });
      drafts[id] = list;
    }
    for (const session of touched) session.persist();
    const undoStaged = stageReconnectDrafts(drafts);
    if (!undoStaged) {
      throw new Error("Couldn’t stage all edits for automatic reapply. Copy or download your drafts first.");
    }
    reconnectHandoffActive = true;
    return () => {
      reconnectHandoffActive = false;
      undoStaged();
    };
  }
  const discard = mode === true || mode === "discard";
  if (discard) {
    // Stage the discard until the native application acknowledges the request.
    const undoStaged = stageForgetReconnectDrafts(live.map(({ session }) => rootKey(session.root)));
    const undo = live.map(({ session, doc }) => {
      const file = doc.conflict ?? doc.file;
      session.update(file.path, { file, text: file.content, conflict: undefined, conflictKind: undefined, recoveryBase: undefined });
      session.persist();
      const staged = session.find(file.path);
      return () => {
        if (session.find(file.path) === staged) session.update(file.path, doc);
        session.persist();
      };
    });
    return () => {
      undoStaged();
      undo.forEach(restore => restore());
    };
  }
  for (const { session, doc } of live) {
    const path = doc.file.path;
    if (session.find(path) !== doc || !await session.save(path)) {
      const latest = session.find(path);
      const reason = latest?.conflictKind === "deleted_on_disk"
        ? "Deleted on disk. Save as a new file or discard it in Code."
        : latest?.conflict
          ? "Changed on disk. Compare it in Code before saving."
          : session.store.getState().error || "Check the file and try again.";
      throw new Error(`Couldn’t save ${path}. ${reason}`);
    }
    session.persist();
  }
  if (pendingCodeChanges().length) throw new Error("More edits arrived. Review them before quitting.");
  for (const id of new Set(live.map(({ session }) => rootKey(session.root)))) forgetReconnectDrafts(id);
  return undefined;
}
