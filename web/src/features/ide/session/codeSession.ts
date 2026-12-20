import { hasEdits, previousView, saveView, unavailableDraft, type SavedTab } from "./codeRecovery";
import { createStore } from "zustand/vanilla";
import type { FileContent } from "../../../api/types";
import type { FileDiff } from "../../../generated/FileDiff";
import { checkoutApi, type CodeRoot } from "../api";

import type { Document, Point, Tool } from "./codeTypes";
export type { Document, Point, Tool } from "./codeTypes";

export const dirty = hasEdits;

function recover(tab: SavedTab, file?: FileContent): Document | null {
  if (!file || file.path !== tab.path || file.binary || file.truncated) {
    if (tab.text === undefined || !tab.base) return null;
    return {
      file: { path: tab.path, content: "", revision: "", size: 0, max_bytes: 0,
        read_only: true, binary: false, truncated: false },
      text: tab.text, pinned: true, jump: tab.point, recoveryBase: tab.base,
    };
  }
  const text = tab.text ?? file.content;
  const changed = tab.base && tab.base !== file.revision && text !== file.content;
  return { file, text, pinned: true, jump: tab.point, conflict: changed ? file : undefined,
    recoveryBase: changed ? tab.base : undefined };
}

export const nameOf = (path: string) => path.split("/").pop() || path;
export const errorText = (error: unknown) => error instanceof Error ? error.message : "Could not complete this action.";
export const rootKey = (root: CodeRoot) => JSON.stringify([root.projectId, root.repoId, root.worktreeId, root.revision]);

type Jump = Point & { revealEditor?(): boolean };

interface Session {
  docs: Document[];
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

function createSession(root: CodeRoot) {
  const api = checkoutApi(root);
  const store = createStore<Session>(() => ({
    recoveryLimited: false, docs: [], active: null, second: null, tool: "Explorer", terminal: false,
    width: 252, version: 0, error: "", loading: "", diff: null, expanded: [], query: "",
  }));
  const { getState: get, setState: set } = store;
  const find = (path: string) => get().docs.find(doc => doc.file.path === path);
  const update = (path: string, patch: Partial<Document>) =>
    set(s => ({ docs: s.docs.map(doc => doc.file.path === path ? { ...doc, ...patch } : doc) }));
  let read: AbortController | undefined;
  let selection = 0;

  // Apply a link's pane change with the successful selection, before the editor
  // can consume its focus request. A failed or superseded read never reveals it.
  const panes = (jump?: Jump) =>
    jump?.revealEditor?.() ? { tool: null, terminal: false } : {};

  function select(path: string, jump?: Jump) {
    selection++;
    read?.abort();
    const { second, active } = get();
    set({ ...panes(jump), active: path, diff: null, loading: "", error: "", second: second === path ? active : second });
  }

  const canExpand = (doc: Document) => doc.file.truncated && !dirty(doc) && !doc.saving;
  async function open(path: string, pin = false, jump?: Jump, full = false) {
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
      update(path, { pinned: previous.pinned || pin, ...(jump ? { jump } : {}) });
      select(path, jump);
      return;
    }
    read?.abort();
    const request = new AbortController();
    read = request;
    set({ loading: path, error: "", diff: null });
    try {
      const file = await api.read(path, request.signal, full || !!retry);
      if (request.signal.aborted) return;
      // Guard.clean can return a canonical spelling different from the link. Also
      // account for edits that arrived while the read was outstanding.
      const current = find(file.path);
      if (current && !(full && canExpand(current))) {
        const recovered = unavailableDraft(current)
          ? recover({ path: file.path, text: current.text, base: current.recoveryBase, point: current.jump }, file)
          : null;
        update(file.path, { ...recovered, pinned: current.pinned || pin, ...(jump ? { jump } : {}) });
        select(file.path, recovered && unavailableDraft(recovered) ? undefined : jump);
        if (recovered && unavailableDraft(recovered)) set({ error: "Still unavailable. Your recovered draft is read-only." });
        return;
      }
      const { docs, second } = get();
      const kept = docs.filter(doc => doc.file.path !== file.path &&
        (doc.pinned || dirty(doc) || doc.saving || doc.file.path === second));
      const parts = file.path.split("/");
      const parents = parts.slice(1).map((_, i) => parts.slice(0, i + 1).join("/"));
      set({
        docs: [...kept, { file, pinned: pin || !!current?.pinned, text: file.content, jump: jump ?? current?.jump }],
        ...panes(jump), active: file.path, loading: "", expanded: [...new Set([...get().expanded, ...parents])],
      });
    } catch (error) {
      if (!request.signal.aborted) set({ error: errorText(error), loading: "" });
    }
  }

  function close(path: string) {
    selection++;
    const { docs, active, second } = get();
    const remaining = docs.filter(doc => doc.file.path !== path);
    const next = active === path ? remaining.at(-1)?.file.path ?? null : active;
    set({ docs: remaining, active: next, second: second === path || second === next ? null : second });
  }

  async function save(path: string, base?: string) {
    const doc = find(path);
    if (!doc || doc.saving || doc.file.read_only || doc.file.binary || doc.file.truncated) return false;
    if (doc.conflict && base === undefined) return false;
    update(path, { saving: true });
    set({ error: "" });
    try {
      const file = await api.save({ path, content: doc.text, base_revision: base ?? doc.file.revision });
      update(path, { file, saving: false, pinned: true, conflict: undefined, recoveryBase: undefined });
      set(s => ({ version: s.version + 1 }));
      return find(path)?.text === file.content;
    } catch (error) {
      if (error && typeof error === "object" && "code" in error && error.code === "file_conflict") {
        try {
          const disk = await api.read(path, undefined, true);
          update(path, { conflict: disk, saving: false });
          return false;
        } catch (failure) {
          set({ error: errorText(failure) });
        }
      } else set({ error: errorText(error) });
      update(path, { saving: false });
      return false;
    }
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
    if (!restored) return;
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
    if (restored) return;
    restored = true;
    const previous = previousView(id);
    if (!previous) return;
    for (const tab of previous.tabs) if (!find(tab.path)) unread.set(tab.path, tab);
    savedOrder = [...unread.keys()];
    const first = previous.active && unread.has(previous.active) ? previous.active : savedOrder[0];
    set({ tool: previous.tool, terminal: previous.terminal, width: previous.width });
    if (first) await reopen(first);
    const second = previous.second && previous.second !== first ? previous.second : null;
    const secondTask = second ? Promise.resolve(reopen(second)).then(() => {
      const current = get();
      if (current.active === first && !current.second && find(second)) set({ second });
    }) : undefined;
    const rest = savedOrder.filter(path => path !== first && path !== second && unread.has(path)).map(path => reopen(path));
    await Promise.all([secondTask, ...rest]);
    savedOrder = [];
  }
  store.subscribe((now, before) => {
    if (now.docs !== before.docs || now.active !== before.active || now.second !== before.second ||
      now.tool !== before.tool || now.terminal !== before.terminal || now.width !== before.width) {
      clearTimeout(pending);
      if (restored) pending = setTimeout(persist, 180);
    }
  });
  return { api, root, store, find, select, update, open, close, save, refresh, positions, persist, restore, restoringDrafts };
}
export type CodeSession = ReturnType<typeof createSession>;
const sessions = new Map<string, CodeSession>();

/** A detached workspace keeps its buffers in this window only. No source in preferences. */
export function sessionFor(root: CodeRoot) {
  const id = rootKey(root);
  const existing = sessions.get(id);
  if (existing) return existing;
  const next = createSession(root);
  sessions.set(id, next);
  return next;
}

export function hasUnsavedCode() {
  return pendingCodeChanges().length > 0;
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

export async function prepareCodeExit(pending: PendingChanges, discard: boolean) {
  const live = pendingCodeChanges();
  if (live.some(change => change.restoring)) {
    throw new Error("Code is still restoring unsaved edits. Wait for recovery to finish and try again.");
  }
  if (live.some(({ doc }) => doc.saving)) throw new Error("A file is being saved. Wait for it to finish, then try again.");
  if (live.length !== pending.length || live.some(({ doc }, i) => pending[i]?.doc !== doc)) {
    throw new Error("The edited files changed. Review the list and try again.");
  }
  if (discard) {
    // Stage the discard until the native application acknowledges the request.
    const undo = live.map(({ session, doc }) => {
      const file = doc.conflict ?? doc.file;
      session.update(file.path, { file, text: file.content, conflict: undefined, recoveryBase: undefined });
      session.persist();
      const staged = session.find(file.path);
      return () => {
        if (session.find(file.path) === staged) session.update(file.path, doc);
        session.persist();
      };
    });
    return () => undo.forEach(restore => restore());
  }
  for (const { session, doc } of live) {
    const path = doc.file.path;
    if (session.find(path) !== doc || !await session.save(path)) {
      const reason = session.find(path)?.conflict ? "Changed on disk. Compare it in Code before saving."
        : session.store.getState().error || "Check the file and try again.";
      throw new Error(`Couldn’t save ${path}. ${reason}`);
    }
    session.persist();
  }
  if (pendingCodeChanges().length) throw new Error("More edits arrived. Review them before quitting.");
  return undefined;
}
