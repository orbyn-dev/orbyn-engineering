import { useEffect, useLayoutEffect, useMemo, useRef } from "react";

const DEFAULT_SCOPE = ".thread-main, .side-chat, .composer-box, .composer-stack, .composer, .direct-composer, form, main";
const INERT_ANCESTOR = "[inert], [hidden], [aria-hidden='true'], [data-closing]";
export const isFocusDropped = (): boolean =>
  document.activeElement === null || document.activeElement === document.body || document.activeElement === document.documentElement;
const isFocusable = (el: HTMLElement | null | undefined): el is HTMLElement =>
  Boolean(el && el.isConnected && !el.matches(":disabled") && !el.closest(INERT_ANCESTOR));
export const focusIfDropped = (target: HTMLElement | null | undefined): void => {
  if (isFocusDropped() && isFocusable(target)) target.focus({ preventScroll: true });
};

export function findThreadFallback(node: HTMLElement | null, scopeSelector = DEFAULT_SCOPE): HTMLElement | null {
  const scope = node?.closest<HTMLElement>(scopeSelector) ?? node?.parentElement;
  if (!scope) return null;
  const textarea = scope.querySelector<HTMLElement>("textarea:not(:disabled)");
  if (isFocusable(textarea) && !node?.contains(textarea)) return textarea;
  for (const el of scope.querySelectorAll<HTMLElement>("button:not(:disabled), [tabindex]:not([tabindex='-1'])")) {
    if (isFocusable(el) && !node?.contains(el)) return el;
  }
  return null;
}

/** Restores focus to a captured fallback when a banner/control hides for the same thread. */
export function useHideFocusRestore(hidden: boolean, threadId: string) {
  const pendingRef = useRef<{ threadId: string; fallback: HTMLElement | null } | null>(null);
  const threadRef = useRef(threadId);
  threadRef.current = threadId;
  useEffect(() => { pendingRef.current = null; }, [threadId]);
  useLayoutEffect(() => {
    const pending = pendingRef.current;
    if (!hidden || !pending) return;
    pendingRef.current = null;
    if (pending.threadId === threadId) focusIfDropped(pending.fallback);
  }, [hidden, threadId]);
  return useMemo(() => ({
    arm(node: HTMLElement | null, fallback?: HTMLElement | null) {
      if (node?.contains(document.activeElement)) pendingRef.current = { threadId: threadRef.current, fallback: fallback !== undefined ? fallback : findThreadFallback(node) };
    },
    armWith(fallback: HTMLElement | null) { pendingRef.current = { threadId: threadRef.current, fallback }; },
    clear() { pendingRef.current = null; },
  }), []);
}

const pickControl = (row?: HTMLElement | null): HTMLElement | null => {
  if (!row) return null;
  if (row instanceof HTMLButtonElement) return isFocusable(row) ? row : null;
  for (const el of row.querySelectorAll<HTMLElement>("button:not(:disabled), input:not(:disabled)")) if (isFocusable(el)) return el;
  return null;
};

/** Restores focus to a neighboring row control or fallback when an item removes itself from a list. */
export function useListRemovalFocus(ids: readonly string[], threadId: string, getEmptyFallback?: () => HTMLElement | null | undefined, focusOnUnmount = false) {
  const rowsRef = useRef(new Map<string, HTMLElement>());
  const pendingRef = useRef<{ threadId: string; id: string; neighbor: string | null; rowEl: HTMLElement | null; container: HTMLElement | null } | null>(null);
  const stateRef = useRef({ ids, threadId, getEmptyFallback });
  stateRef.current = { ids, threadId, getEmptyFallback };
  useEffect(() => { pendingRef.current = null; }, [threadId]);
  useLayoutEffect(() => {
    const pending = pendingRef.current;
    if (!pending) return;
    if (pending.threadId !== threadId) { pendingRef.current = null; return; }
    if (ids.includes(pending.id)) return;
    pendingRef.current = null;
    const neighbor = (pending.neighbor ? pickControl(rowsRef.current.get(pending.neighbor)) : null) ?? ids.map((id) => pickControl(rowsRef.current.get(id))).find(Boolean) ?? null;
    focusIfDropped(neighbor ?? stateRef.current.getEmptyFallback?.() ?? pending.container);
  }, [ids, threadId]);
  useLayoutEffect(() => () => {
    if (!focusOnUnmount || !pendingRef.current) return;
    const pending = pendingRef.current;
    pendingRef.current = null;
    if (!isFocusDropped() && !pending.rowEl?.contains(document.activeElement)) return;
    if (isFocusable(pending.container)) pending.container.focus({ preventScroll: true });
  }, [focusOnUnmount]);
  return useMemo(() => ({
    bind: (id: string) => (node: HTMLElement | null) => { if (node) rowsRef.current.set(id, node); else rowsRef.current.delete(id); },
    arm(id: string, index: number, containerNode?: HTMLElement | null) {
      const rowEl = rowsRef.current.get(id) ?? null;
      if (!rowEl?.contains(document.activeElement)) return;
      const { ids: curIds, threadId: curThread } = stateRef.current;
      pendingRef.current = { threadId: curThread, id, neighbor: curIds[index + 1] ?? curIds[index - 1] ?? null, rowEl, container: containerNode ? findThreadFallback(containerNode) : null };
    },
    clear() { pendingRef.current = null; },
    pendingId: () => pendingRef.current?.id ?? null,
    row: (id: string) => rowsRef.current.get(id),
  }), []);
}
