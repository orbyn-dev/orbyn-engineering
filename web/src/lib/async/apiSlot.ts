import { useEffect, useState } from "react";

export interface VersionedApiSlot<T> {
  get(): T;
  set(next: T | null): void;
  useVersion(): number;
}

/** Creates an isolated mutable API slot with a React version subscription hook for runtime/test client swaps. */
export function createApiSlot<T>(fallback: T | (() => T), onChange?: () => void): VersionedApiSlot<T> {
  const resolveFallback = typeof fallback === "function" ? (fallback as () => T) : () => fallback;
  let current: T = resolveFallback();
  let version = 0;
  const listeners = new Set<() => void>();

  return {
    get: () => current,
    set: (next: T | null) => {
      onChange?.();
      current = next ?? resolveFallback();
      version += 1;
      for (const listener of listeners) listener();
    },
    useVersion: () => {
      const [seen, setSeen] = useState(version);
      useEffect(() => {
        const listener = () => setSeen(version);
        listeners.add(listener);
        listener();
        return () => { listeners.delete(listener); };
      }, []);
      return seen;
    },
  };
}
