import { useEffect, useRef, type RefObject } from "react";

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
