import { useCallback, useLayoutEffect, useMemo, useRef } from "react";
import { viewportBounds } from "../../../ui/usePopover";

const NAVIGATION_KEYS = new Set(["Tab", "ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End"]);

interface TrackingSession {
  target: HTMLElement;
  rafId: number | null;
  cleanup: () => void;
}

/**
 * Scrolls `scroller` just enough to keep `target` and a breathing margin (default 12 CSS px,
 * covering a 2px outline + 2px offset) completely visible inside `scroller`.
 */
export function revealDialogTarget(scroller: HTMLElement, target: HTMLElement, pad = 12): void {
  const sRect = scroller.getBoundingClientRect();
  const tRect = target.getBoundingClientRect();
  if (sRect.height <= 0 || tRect.height <= 0) {
    target.scrollIntoView?.({ block: "nearest" });
    return;
  }
  const { scale } = viewportBounds();
  const padPx = pad * scale;
  if (tRect.height > sRect.height) {
    if (tRect.top < sRect.top || (tRect.top > sRect.top + padPx && tRect.bottom > sRect.bottom)) {
      scroller.scrollTop = Math.max(0, scroller.scrollTop + Math.floor((tRect.top - (sRect.top + padPx)) / scale));
    }
    return;
  }
  const effPadPx = Math.min(padPx, Math.max(0, (sRect.height - tRect.height) / 2));
  if (tRect.bottom + effPadPx > sRect.bottom) {
    scroller.scrollTop += Math.ceil((tRect.bottom + effPadPx - sRect.bottom) / scale);
  } else if (tRect.top - effPadPx < sRect.top) {
    scroller.scrollTop = Math.max(0, scroller.scrollTop - Math.ceil((sRect.top + effPadPx - tRect.top) / scale));
  }
}

/**
 * Keeps a restored focus target inside `.dialog-body` visible across immediate return and
 * async layout shifts, while cancelling immediately on deliberate user scroll or focus movement.
 */
export function useDialogFocusReveal(dialogId: string, active: boolean) {
  const activeRef = useRef(active);
  activeRef.current = active;
  const sessionRef = useRef<TrackingSession | null>(null);

  const clear = useCallback(() => {
    const session = sessionRef.current;
    if (!session) return;
    sessionRef.current = null;
    if (session.rafId !== null) cancelAnimationFrame(session.rafId);
    session.cleanup();
  }, []);

  const track = useCallback((target: HTMLElement) => {
    clear();
    if (!activeRef.current || !target.isConnected) return;
    const dialog = document.getElementById(dialogId);
    const body = dialog?.querySelector<HTMLElement>(".dialog-body") ?? null;
    if (!dialog || !body || !body.contains(target)) return;

    revealDialogTarget(body, target);
    let expectedScrollTop = body.scrollTop;

    const observed = new Set<Element>();
    let mutationObserver: MutationObserver | null = null;
    let resizeObserver: ResizeObserver | null = null;
    const cancel = () => clear();
    const cancelOnKeyDown = (event: KeyboardEvent) => { if (NAVIGATION_KEYS.has(event.key)) clear(); };
    const cancelOnFocusIn = (event: FocusEvent) => { if (event.target !== target) clear(); };
    const cancelOnScroll = () => {
      if (Math.abs(body.scrollTop - expectedScrollTop) <= 1) return;
      const maxScrollTop = Math.max(0, body.scrollHeight - body.clientHeight);
      if (body.clientHeight > 0 && body.scrollTop < expectedScrollTop && Math.abs(body.scrollTop - maxScrollTop) <= 1) {
        expectedScrollTop = body.scrollTop;
        return;
      }
      clear();
    };

    const session: TrackingSession = {
      target,
      rafId: null,
      cleanup: () => {
        mutationObserver?.disconnect();
        resizeObserver?.disconnect();
        observed.clear();
        body.removeEventListener("scroll", cancelOnScroll);
        dialog.removeEventListener("wheel", cancel, true);
        dialog.removeEventListener("touchstart", cancel, true);
        dialog.removeEventListener("pointerdown", cancel, true);
        dialog.removeEventListener("keydown", cancelOnKeyDown, true);
        document.removeEventListener("focusin", cancelOnFocusIn, true);
      },
    };
    sessionRef.current = session;

    const revealIfActive = () => {
      if (sessionRef.current !== session || !activeRef.current) return;
      if (!target.isConnected || !body.isConnected || !body.contains(target)) return clear();
      if (document.activeElement === target) {
        revealDialogTarget(body, target);
        expectedScrollTop = body.scrollTop;
      }
    };

    resizeObserver = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(revealIfActive);
    const syncResizeTargets = () => {
      if (!resizeObserver) return;
      const next = new Set<Element>([body, target, ...Array.from(body.children)]);
      for (const el of observed) if (!next.has(el)) { resizeObserver.unobserve(el); observed.delete(el); }
      for (const el of next) if (!observed.has(el)) { resizeObserver.observe(el); observed.add(el); }
    };
    syncResizeTargets();

    mutationObserver = typeof MutationObserver === "undefined"
      ? null
      : new MutationObserver(() => { syncResizeTargets(); revealIfActive(); });
    mutationObserver?.observe(body, { childList: true, subtree: true });

    body.addEventListener("scroll", cancelOnScroll, { passive: true });
    dialog.addEventListener("wheel", cancel, { capture: true, passive: true });
    dialog.addEventListener("touchstart", cancel, { capture: true, passive: true });
    dialog.addEventListener("pointerdown", cancel, true);
    dialog.addEventListener("keydown", cancelOnKeyDown, true);
    document.addEventListener("focusin", cancelOnFocusIn, true);

    session.rafId = requestAnimationFrame(() => {
      if (sessionRef.current !== session) return;
      session.rafId = null;
      revealIfActive();
    });
  }, [clear, dialogId]);

  useLayoutEffect(() => { if (!active) clear(); }, [active, clear]);
  useLayoutEffect(() => () => clear(), [dialogId, clear]);

  return useMemo(() => ({ track, clear }), [track, clear]);
}
