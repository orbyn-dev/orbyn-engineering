import { create } from "zustand";

export type UndoAction = "Settled" | "Snoozed" | "Unpinned" | "Archived" | "Discarded";

export const UNDO_MS = 5000;

interface UndoEntry {
  action: UndoAction;
  snooze?: {
    threadId: string;
    before: string | null | undefined;
    until: string;
    isCurrent: () => boolean;
  };
  undo: () => Promise<unknown>;
}

interface UndoState {
  notice: { action: UndoAction; count: number } | null;
}

export const useUndoNotice = create<UndoState>(() => ({ notice: null }));

let entries: UndoEntry[] = [];
let expiry: ReturnType<typeof setTimeout> | undefined;
/** A new notice owns the shortcut, even in a field, until another key or an edit. */
let shortcutClaimed = false;

const clear = () => {
  clearTimeout(expiry);
  entries = [];
  shortcutClaimed = false;
  useUndoNotice.setState({ notice: null });
};

/** Adjacent multi-item actions undo together; single-slot draft discards supersede the prior discard. */
export function pushUndo(action: UndoAction, undo: () => Promise<unknown>, snooze?: UndoEntry["snooze"]): void {
  if (entries.at(-1)?.action !== action || action === "Discarded") entries = [];
  const previous = snooze && entries.find((entry) => entry.snooze?.threadId === snooze.threadId);
  if (previous && snooze) {
    // Preserve the first deadline only across consecutive changes, never across a wake.
    if (previous.snooze?.until !== snooze.before) previous.undo = undo;
    previous.snooze = snooze;
  } else {
    entries = [...entries, { action, undo, snooze }];
  }
  shortcutClaimed = true;
  useUndoNotice.setState({ notice: { action, count: entries.length } });
  clearTimeout(expiry);
  expiry = setTimeout(clear, UNDO_MS);
}

export async function undoLatest(): Promise<void> {
  const taken = entries;
  clear();
  await Promise.all(taken.filter((entry) => !entry.snooze || entry.snooze.isCurrent()).map((entry) => entry.undo()));
}

export function undoHasShortcut(): boolean {
  return shortcutClaimed;
}

export function releaseUndoShortcut(): void {
  shortcutClaimed = false;
}

const isMac = () => /mac|iphone|ipad/i.test(navigator.platform);

export const modKeyLabel = () => (isMac() ? "⌘" : "Ctrl+");

export const undoLabel = () => `${modKeyLabel()}Z to undo`;
