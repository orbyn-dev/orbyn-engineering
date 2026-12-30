import { useEffect, type RefObject } from "react";

export interface RevealTarget {
  id: string;
  anchor?: boolean;
  seq?: number;
}

const REVEAL_TIMEOUT_MS = 4_000;
const MAX_UNFOCUSABLE_RETRIES = 8;

const hasTargetFocus = (row: HTMLElement): boolean => {
  const active = document.activeElement;
  return row.isConnected && (active === row || (active instanceof Node && row.contains(active)));
};

const isRouteFallbackFocus = (el: Element): boolean =>
  el.hasAttribute("data-page-title") || el.id === "main" || el === document.body || el === document.documentElement;

/** Reveals, scrolls to, focuses, and rings a target setting row through async mounts/remounts. */
export function useSettingsRowReveal(
  pageRef: RefObject<HTMLElement | null>,
  target: RevealTarget | null,
  current: string,
  fallbackTargets: Readonly<Record<string, string>>,
) {
  const targetId = target?.id ?? null;
  const targetSeq = target?.seq ?? 0;

  useEffect(() => {
    if (!targetId) return;
    const page = pageRef.current;
    if (!page) return;

    let frame = 0;
    let timeoutId = 0;
    let cancelled = false;
    let observationStopped = false;
    let ringed: HTMLElement | null = null;
    let layout: ResizeObserver | undefined;
    let focusAttempts = 0;
    const revealedRows = new WeakSet<HTMLElement>();

    const findRow = (): HTMLElement | null => {
      const primary = page.querySelector<HTMLElement>(`[id="${targetId}"]`);
      if (primary?.isConnected) return primary;
      const fallbackId = fallbackTargets[targetId];
      const fallback = fallbackId ? page.querySelector<HTMLElement>(`[id="${fallbackId}"]`) : null;
      return fallback?.isConnected ? fallback : null;
    };

    const stopFollowing = () => {
      layout?.disconnect();
      layout = undefined;
      page.removeEventListener("wheel", stopFollowing, true);
      page.removeEventListener("touchmove", stopFollowing, true);
    };

    const clearRingOnly = () => {
      stopFollowing();
      if (!ringed) return;
      ringed.removeAttribute("data-anchored");
      ringed.removeAttribute("data-focus-kept");
      ringed.removeEventListener("blur", onRowBlur);
      ringed = null;
    };

    const stopObserving = () => {
      if (observationStopped) return;
      observationStopped = true;
      cancelAnimationFrame(frame);
      clearTimeout(timeoutId);
      frame = timeoutId = 0;
      observer.disconnect();
      document.removeEventListener("focusin", onFocusIn, true);
    };

    const cancelAll = () => {
      if (cancelled) return;
      cancelled = true;
      stopObserving();
      clearRingOnly();
      document.removeEventListener("pointerdown", cancelAll, true);
      document.removeEventListener("keydown", cancelAll, true);
    };

    const onFocusIn = (event: FocusEvent) => {
      if (cancelled || observationStopped) return;
      const focused = event.target;
      if (!(focused instanceof Element) || isRouteFallbackFocus(focused)) return;
      const row = ringed ?? findRow();
      if (row && (focused === row || row.contains(focused))) return;
      cancelAll();
    };

    const onRowBlur = (event: FocusEvent) => {
      const currentRinged = ringed;
      if (!currentRinged) return;
      // Detached node means React replaced it during loading; wait for the replacement unless user interacted.
      if (!currentRinged.isConnected && !cancelled && !observationStopped) {
        clearRingOnly();
        reveal();
        return;
      }
      if (event.relatedTarget instanceof Element && currentRinged.contains(event.relatedTarget)) return;
      cancelAll();
    };

    const attachLayoutFollow = (row: HTMLElement, scroller: Element | null) => {
      const body = row.closest(".settings-body");
      if (!scroller || !body || typeof ResizeObserver === "undefined") return;
      layout = new ResizeObserver(() => {
        if (ringed !== row || !row.isConnected) return;
        const bounds = scroller.getBoundingClientRect();
        const box = row.getBoundingClientRect();
        if (bounds.height > 0 && box.height > bounds.height) {
          if (box.top < bounds.top || box.top > bounds.bottom - 44) row.scrollIntoView?.({ block: "start" });
        } else if (box.height <= bounds.height && (box.top < bounds.top || box.bottom > bounds.bottom)) {
          row.scrollIntoView?.({ block: "center" });
        }
      });
      layout.observe(body);
      layout.observe(scroller);
      page.addEventListener("wheel", stopFollowing, { capture: true, passive: true });
      page.addEventListener("touchmove", stopFollowing, { capture: true, passive: true });
    };

    const dispatchRevealIfNeeded = (row: HTMLElement) => {
      if (!revealedRows.has(row)) {
        revealedRows.add(row);
        row.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
      }
      return !row.closest("[hidden]") && !row.closest("[inert]");
    };

    const reveal = () => {
      if (cancelled || observationStopped) return;
      if (ringed) {
        if (ringed.isConnected && hasTargetFocus(ringed)) return;
        if (!ringed.isConnected) clearRingOnly();
        else return;
      }
      const row = findRow();
      if (!row || !dispatchRevealIfNeeded(row)) return;

      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        frame = 0;
        if (cancelled || observationStopped || !page.isConnected) return;
        const liveRow = findRow();
        if (!liveRow || !liveRow.isConnected || !dispatchRevealIfNeeded(liveRow)) return;

        const scroller = liveRow.closest(".settings-scroll");
        const bounds = scroller?.getBoundingClientRect();
        const box = liveRow.getBoundingClientRect();
        liveRow.scrollIntoView?.({ block: bounds && bounds.height > 0 && box.height > bounds.height ? "start" : "center" });
        liveRow.setAttribute("data-focus-kept", "true");
        liveRow.focus({ preventScroll: true });

        if (!liveRow.isConnected || !hasTargetFocus(liveRow)) {
          liveRow.removeAttribute("data-focus-kept");
          if (++focusAttempts < MAX_UNFOCUSABLE_RETRIES) reveal();
          return;
        }

        focusAttempts = 0;
        clearRingOnly();
        ringed = liveRow;
        liveRow.setAttribute("data-anchored", "true");
        liveRow.addEventListener("blur", onRowBlur);
        attachLayoutFollow(liveRow, scroller);
      });
    };

    const observer = new MutationObserver(() => { if (!ringed) focusAttempts = 0; reveal(); });
    document.addEventListener("pointerdown", cancelAll, true);
    document.addEventListener("keydown", cancelAll, true);
    document.addEventListener("focusin", onFocusIn, true);
    observer.observe(page, { childList: true, subtree: true, attributes: true, attributeFilter: ["hidden", "inert"] });
    timeoutId = window.setTimeout(() => { stopObserving(); if (!ringed) cancelAll(); }, REVEAL_TIMEOUT_MS);

    reveal();
    return cancelAll;
  }, [pageRef, targetId, targetSeq, current, fallbackTargets]);
}
