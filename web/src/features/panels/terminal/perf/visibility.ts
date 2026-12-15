import { useSyncExternalStore } from "react";

const isVisible = () => typeof document === "undefined" || !document.hidden;

/** Subscribes to document visibility changes (`visibilitychange`) and returns an unsubscribe callback. */
export function subscribeVisibility(listener: () => void): () => void {
  if (typeof document === "undefined") return () => undefined;
  document.addEventListener("visibilitychange", listener);
  return () => document.removeEventListener("visibilitychange", listener);
}

/** Reactive `true` while the document is visible (`!document.hidden`). */
export function useDocumentVisible(): boolean {
  return useSyncExternalStore(subscribeVisibility, isVisible, () => true);
}
