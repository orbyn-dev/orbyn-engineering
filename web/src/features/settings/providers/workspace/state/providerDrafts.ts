/** Unsent editor state in Settings → Providers, kept for the mounted workspace so a readiness Recheck, Recheck all, model
 * refresh or window refocus never discards a draft. Cleared when Settings → Providers unmounts, or when the editor saves or
 * is explicitly cancelled. */
import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";

const drafts = new Map<string, unknown>();

export function readProviderDraft<T>(slot: string): T | undefined {
  return drafts.has(slot) ? (drafts.get(slot) as T) : undefined;
}

export function writeProviderDraft<T>(slot: string, value: T): void {
  drafts.set(slot, value);
}

export function clearProviderDraft(slot: string): void {
  drafts.delete(slot);
}

export function clearProviderDrafts(): void {
  drafts.clear();
}

/** State mirrored into the workspace draft store. `initial` seeds a slot with no stored draft; a stored draft wins on mount
 * and when the slot changes (for example switching project or target), so returning to an editor restores the unsent value. */
export function useDraftValue<T>(slot: string, initial: T | (() => T)): [T, Dispatch<SetStateAction<T>>, () => void] {
  const seed = (): T => {
    if (drafts.has(slot)) return drafts.get(slot) as T;
    return typeof initial === "function" ? (initial as () => T)() : initial;
  };
  const [value, setValue] = useState<T>(seed);
  const slotRef = useRef(slot);
  const initialRef = useRef(initial);
  initialRef.current = initial;
  useEffect(() => {
    if (slotRef.current === slot) return;
    slotRef.current = slot;
    const fallback = typeof initialRef.current === "function" ? (initialRef.current as () => T)() : initialRef.current;
    setValue(drafts.has(slot) ? (drafts.get(slot) as T) : fallback);
  }, [slot]);
  const set = useCallback((next: SetStateAction<T>) => {
    setValue((previous) => {
      const resolved = typeof next === "function" ? (next as (prev: T) => T)(previous) : next;
      drafts.set(slot, resolved);
      return resolved;
    });
  }, [slot]);
  const clear = useCallback(() => {
    drafts.delete(slot);
    setValue(typeof initialRef.current === "function" ? (initialRef.current as () => T)() : initialRef.current);
  }, [slot]);
  return [value, set, clear];
}
