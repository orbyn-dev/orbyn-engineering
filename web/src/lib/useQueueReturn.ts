import { createContext, createElement, useContext, useEffect, useRef, useState, type ReactNode, type RefObject } from "react";

// Keep the current queue's place across its list and detail screens.
type Places = Map<() => unknown, unknown>;
const QueueContext = createContext<Places | null>(null);

// Hold just the last queue detour in memory. History receives only its opaque
// key. A fresh visit to the same URL must not inherit the old filters.
let detour: { key: string; href: string; places: Places | null } | undefined;

export function queueReturnKey() {
  return detour && window.history.state?.orbynQueueReturn === detour.key && window.location.hash === detour.href
    ? detour.key : undefined;
}

export function useRememberQueue() {
  const places = useContext(QueueContext);
  return (href: string) => {
    const key = crypto.getRandomValues(new Uint32Array(4)).join("-");
    window.history.replaceState({ ...window.history.state, orbynQueueReturn: key }, "", href);
    detour = { key, href, places };
    return key;
  };
}

export function QueueScope({ children }: { children: ReactNode }) {
  const [places] = useState<Places>(() => queueReturnKey() && detour?.places ? detour.places : new Map());
  return createElement(QueueContext.Provider, { value: places }, children);
}

export function useQueuePlace<T>(create: () => T): T {
  const places = useContext(QueueContext);
  const [place] = useState(() => (places?.get(create) as T | undefined) ?? create());
  useEffect(() => {
    places?.set(create, place);
  }, [places, create, place]);
  return place;
}

export interface QueueBookmark {
  key: string;
  index: number;
  mainTop: number;
  listTop: number;
}

/** Keep a route's place only until its detail closes. A refreshed queue can move or lose a row. */
export function useQueueReturn(selector: string, ready: boolean, savedPlace?: RefObject<QueueBookmark | null>) {
  const local = useRef<QueueBookmark | null>(null);
  const bookmark = savedPlace ?? local;
  useEffect(() => {
    if (!ready || !bookmark.current) return;
    const saved = bookmark.current;
    const frame = requestAnimationFrame(() => {
      bookmark.current = null;
      const buttons = [...document.querySelectorAll<HTMLElement>(selector)];
      const button = buttons.find((item) => item.dataset.queueKey === saved.key) ?? buttons[Math.min(saved.index, buttons.length - 1)];
      if (!button) {
        document.querySelector<HTMLElement>("[data-page-title]")?.focus();
        return;
      }
      const main = button.closest("main");
      const list = button.closest<HTMLElement>("[data-queue]");
      if (main) main.scrollTop = saved.mainTop;
      if (list) list.scrollTop = saved.listTop;
      button.setAttribute("data-focus-kept", "true");
      button.addEventListener("blur", () => button.removeAttribute("data-focus-kept"), { once: true });
      button.focus({ preventScroll: true });
      button.scrollIntoView?.({ block: "nearest" });
    });
    return () => cancelAnimationFrame(frame);
  }, [selector, ready, bookmark]);

  return (key: string) => {
    const buttons = [...document.querySelectorAll<HTMLElement>(selector)];
    const index = buttons.findIndex((item) => item.dataset.queueKey === key);
    const button = buttons[index];
    if (button) bookmark.current = {
      key, index, mainTop: button.closest("main")?.scrollTop ?? 0,
      listTop: button.closest<HTMLElement>("[data-queue]")?.scrollTop ?? 0,
    };
  };
}

/** A refresh may reorder matches without changing the item being edited. Use the
 * current row object, but only choose another identity if the old one left the results. */
export function useQueuePreview<T>(rows: readonly T[], keyOf: (row: T) => string) {
  const [pinned, setPinned] = useState<string | null>(null);
  const preview = (pinned === null ? undefined : rows.find((row) => keyOf(row) === pinned)) ?? rows[0];
  const key = preview === undefined ? null : keyOf(preview);
  useEffect(() => {
    if (key !== null) setPinned(key);
  }, [key]);
  return preview;
}
