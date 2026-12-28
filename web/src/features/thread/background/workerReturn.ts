import { createContext, useEffect, useState, type RefObject } from "react";
import { navigate, routeHref } from "../../../product/state/route";
import type { Anchor } from "../timeline/useRowWindow";

export const ReturningWorkerCall = createContext<string | null>(null);

interface Origin {
  parentId: string;
  callId: string;
  childId: string;
  anchor: Anchor | null;
  live: boolean;
}

const onThread = (id: string) => location.hash === routeHref({ name: "thread", id });
let returning: Origin | null = null;

function match(root: ParentNode, { callId, childId, live }: Origin) {
  if (live) {
    const chip = Array.from(root.querySelectorAll<HTMLElement>("[data-worker-chip]"))
      .find((node) => node.dataset.workerChip === callId && node.dataset.workerChild === childId);
    if (chip) return chip;
  }
  return Array.from(root.querySelectorAll<HTMLElement>("[data-worker-call]"))
    .find((node) => node.dataset.workerCall === callId && node.dataset.workerChild === childId)
    ?? Array.from(root.querySelectorAll<HTMLElement>("[data-worker-summary]"))
      .find((node) => node.dataset.workerSummary === callId);
}

export function openWorkerTranscript(parentId: string, callId: string, childId: string, opener: HTMLElement) {
  if (!onThread(parentId)) return;
  const live = !!opener.closest(".subagent-detail");
  // The phone sheet is a portal. Bind it to the visible parent, never a parked sibling.
  const box = opener.closest(".thread-layout")?.querySelector(".transcript") ??
    Array.from(document.querySelectorAll<HTMLElement>("[data-worker-parent]"))
      .find((node) => node.dataset.workerParent === parentId && !node.closest("[hidden], [inert], [aria-hidden=true]"))
    ?? opener.closest(".transcript");
  const row = live
    ? Array.from(box?.querySelectorAll("[data-entry]") ?? [])
      .find((node) => node.getBoundingClientRect().bottom >= box!.getBoundingClientRect().top)
    : opener.closest("[data-entry]") ?? Array.from(box?.querySelectorAll<HTMLElement>("[data-worker-summary]") ?? [])
      .find((node) => node.dataset.workerSummary === callId)?.closest("[data-entry]");
  const key = row?.getAttribute("data-entry");
  const anchor = key && box && row ? { key, offset: row.getBoundingClientRect().top - box.getBoundingClientRect().top } : null;
  navigate({ name: "thread", id: childId });
  if (!onThread(childId)) return;
  // Keep IDs and a reading position on this visit only. Back also works after reloading the child.
  history.replaceState({ ...history.state, workerOrigin: { parentId, callId, childId, anchor, live } }, "");
}

export function useWorkerParent(childId: string, parentId: string | null) {
  const origin: Origin | undefined = history.state?.workerOrigin;
  const linked = parentId && origin?.parentId === parentId && origin.childId === childId ? origin : null;
  useEffect(() => {
    if (!linked) return;
    const back = () => {
      returning = onThread(linked.parentId) ? linked : null;
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || !onThread(childId)) return;
      if (document.querySelector("dialog[open], [aria-modal='true'], [data-menu-root], [data-popover-root]")) return;
      if (event.target instanceof Element && event.target.closest("input, textarea, [contenteditable=true]")) return;
      event.preventDefault();
      history.back();
    };
    window.addEventListener("popstate", back);
    window.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("popstate", back);
      window.removeEventListener("keydown", escape);
    };
  }, [childId, linked]);
  return () => {
    if (linked) history.back();
    else if (parentId) navigate({ name: "thread", id: parentId });
  };
}

export function useWorkerReturn(parentId: string, scroller: RefObject<HTMLElement | null>) {
  const [origin] = useState(() => returning?.parentId === parentId ? returning : null);
  useEffect(() => {
    const box = scroller.current;
    if (!origin || !box) return;
    if (returning === origin) returning = null;
    const root = box.closest(".thread-layout") ?? box;
    const done = () => {
      observer.disconnect();
      clearTimeout(deadline);
      cancelAnimationFrame(frame);
      document.removeEventListener("pointerdown", done);
      document.removeEventListener("keydown", done);
    };
    const focus = () => {
      if (!onThread(parentId) || box.closest("[hidden], [inert], [aria-hidden=true]")) return done();
      // A completed run removes its live chips. Keep focus at the reading place if the row is folded.
      const target = match(root, origin) ?? (origin.live && box.querySelector("[data-entry]") ? box : null);
      if (!target) return;
      done();
      target.focus({ preventScroll: true });
    };
    const observer = new MutationObserver(focus);
    observer.observe(root, { childList: true, subtree: true });
    const frame = requestAnimationFrame(focus);
    const deadline = setTimeout(done, 5000);
    document.addEventListener("pointerdown", done);
    document.addEventListener("keydown", done);
    return done;
  }, [origin, parentId, scroller]);
  return origin;
}
