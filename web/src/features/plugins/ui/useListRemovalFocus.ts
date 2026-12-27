import { useEffect, useRef, type RefObject } from "react";

export function isFocusRestorable(trigger?: HTMLElement | null): boolean {
  const active = document.activeElement;
  return !active || active === document.body || active === document.documentElement || (Boolean(trigger) && active === trigger);
}

/** Restores focus to the next remaining row's action button (or fallback heading) after row removal. */
export function useListRemovalFocus<T>(
  items: readonly T[],
  getKey: (item: T) => string,
  fallbackRef: RefObject<HTMLElement | null>,
  blocked = false,
) {
  const itemRefs = useRef(new Map<string, HTMLButtonElement | null>());
  const pendingRef = useRef<{ key: string; index: number; trigger: HTMLButtonElement | null } | null>(null);
  const getKeyRef = useRef(getKey);
  getKeyRef.current = getKey;

  useEffect(() => {
    const pending = pendingRef.current;
    if (!pending || blocked || items.some((item) => getKeyRef.current(item) === pending.key)) return;
    pendingRef.current = null;
    if (!isFocusRestorable(pending.trigger)) return;
    const next = items[Math.min(pending.index, items.length - 1)];
    if (next) itemRefs.current.get(getKeyRef.current(next))?.focus();
    else fallbackRef.current?.focus();
  }, [blocked, fallbackRef, items]);

  return {
    refFor: (key: string) => (node: HTMLButtonElement | null) => {
      if (node) itemRefs.current.set(key, node);
      else itemRefs.current.delete(key);
    },
    track: (key: string, index: number) => {
      pendingRef.current = { key, index, trigger: itemRefs.current.get(key) ?? null };
    },
    clear: (key: string) => {
      if (pendingRef.current?.key === key) pendingRef.current = null;
    },
  };
}
