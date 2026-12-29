import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { flushSync } from "react-dom";
import { create } from "zustand";

/** Viewer layout only: moving a tab never recreates its service-owned browser. */
export const useBrowserPanels = create<{
  moved: Record<string, string>;
  move(threadId: string, tabId: string | null): void;
}>((set) => ({
  moved: {},
  move(threadId, tabId) {
    set((state) => {
      const moved = { ...state.moved };
      if (tabId) moved[threadId] = tabId;
      else delete moved[threadId];
      return { moved };
    });
  },
}));

export function previewWindowRoute(hash: string): { threadId: string; tabId: string } | null {
  const match = /^#\/preview\/([A-Za-z0-9_-]{1,128})\/([A-Za-z0-9_-]{1,128})$/.exec(hash);
  return match?.[1] && match[2] ? { threadId: match[1], tabId: match[2] } : null;
}

const ownsFocus = (root: HTMLElement | null) => {
  const active = document.activeElement;
  return !active || active === document.body || Boolean(root?.contains(active));
};

/** Flushes `update` and moves focus to `target()` when focus was inside `root` or dropped to `<body>`. */
export function focusIfOwned(root: RefObject<HTMLElement | null>, update: () => void, target: () => HTMLElement | null | undefined): void {
  const shouldFocus = ownsFocus(root.current);
  flushSync(update);
  if (shouldFocus) target()?.focus();
}

/** Restores focus to the adjacent browser tab (or address bar) after an async tab close removes the tab from `list`. */
export function useTabCloseFocus(
  chrome: RefObject<HTMLElement | null>,
  threadId: string,
  list: readonly { id: string }[],
  hideRedundantTabs: boolean,
  selectedId: string | undefined,
  close: (tabId: string) => Promise<boolean>,
): (tabId: string) => void {
  const pendingRef = useRef<{ closedId: string; neighbourId: string | null } | null>(null);
  useEffect(() => { pendingRef.current = null; }, [threadId]);
  useEffect(() => {
    const pending = pendingRef.current;
    if (!pending || list.some((entry) => entry.id === pending.closedId)) return;
    pendingRef.current = null;
    if (!ownsFocus(chrome.current)) return;
    const nextTab = pending.neighbourId
      ? chrome.current?.querySelector<HTMLElement>(`.browser-tabs [data-tab-id="${CSS.escape(pending.neighbourId)}"]`)
      : null;
    (nextTab ?? chrome.current?.querySelector<HTMLInputElement>("[data-preview-address]"))?.focus();
  }, [chrome, list, hideRedundantTabs, selectedId]);
  return (tabId: string) => {
    const at = list.findIndex((entry) => entry.id === tabId);
    if (ownsFocus(chrome.current)) {
      pendingRef.current = { closedId: tabId, neighbourId: (list[at + 1] ?? list[at - 1])?.id ?? null };
    }
    void close(tabId).then((ok) => {
      if (!ok && pendingRef.current?.closedId === tabId) pendingRef.current = null;
    });
  };
}

const isFocusLost = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

/** Keeps focus on the remounting address input while a newly opened tab loads, unless the user moves focus away. */
export function useTabOpenFocus(
  chrome: RefObject<HTMLElement | null>,
  threadId: string,
  selectedId: string | undefined,
  shown: string,
  isPrivate: boolean,
  draftTab: boolean,
) {
  const pendingRef = useRef<{ threadId: string; tabId: string | null } | null>(null);
  useLayoutEffect(() => {
    const pending = pendingRef.current;
    if (!pending) return;
    if (pending.threadId !== threadId) {
      pendingRef.current = null;
      return;
    }
    if (draftTab) return;
    const current = document.activeElement;
    const lost = isFocusLost(current);
    if (!lost && !current?.matches("[data-preview-address]")) {
      pendingRef.current = null;
      return;
    }
    if (lost) chrome.current?.querySelector<HTMLInputElement>("[data-preview-address]")?.focus();
    if (pending.tabId !== null && selectedId === pending.tabId) pendingRef.current = null;
  }, [chrome, threadId, selectedId, shown, isPrivate, draftTab]);
  return {
    arm() {
      const activeEl = document.activeElement;
      if (isFocusLost(activeEl) || activeEl?.matches("[data-preview-address]") || chrome.current?.contains(activeEl)) {
        pendingRef.current = { threadId, tabId: null };
      }
    },
    confirm(tabId: string) {
      const current = document.activeElement;
      const moved = !isFocusLost(current) && !current?.matches("[data-preview-address]");
      if (moved) pendingRef.current = null;
      else if (pendingRef.current?.threadId === threadId) pendingRef.current = { threadId, tabId };
    },
    clear() {
      if (pendingRef.current?.threadId === threadId) pendingRef.current = null;
    },
  };
}
