import { useLayoutEffect, useRef } from "react";

/** Moves focus once to the opposite view's stable control when switching between Reviews and Table view. */
export function usePullsViewFocus(showingTable: boolean, blocked: boolean) {
  const backToReviewsRef = useRef<HTMLButtonElement>(null);
  const moreOptionsRef = useRef<HTMLButtonElement>(null);
  const reviewsRootRef = useRef<HTMLDivElement>(null);
  const tableRootRef = useRef<HTMLDivElement>(null);
  const pending = useRef<{ to: "table" | "reviews"; origin: Element | null } | null>(null);

  useLayoutEffect(() => {
    const next = pending.current;
    if (!next || blocked) return;
    if (next.to === "table" && !showingTable) return;
    if (next.to === "reviews" && showingTable) return;
    pending.current = null;
    const active = document.activeElement;
    const focusLost = !active || active === document.body || active === document.documentElement || !active.isConnected;
    if (!focusLost && active !== next.origin) return;
    const target = next.to === "table"
      ? backToReviewsRef.current ?? tableRootRef.current?.querySelector<HTMLElement>("[data-page-title]")
      : moreOptionsRef.current ?? reviewsRootRef.current?.querySelector<HTMLElement>("[data-page-title]");
    if (!target) return;
    target.setAttribute("data-focus-kept", "true");
    target.addEventListener("blur", () => target.removeAttribute("data-focus-kept"), { once: true });
    target.focus({ preventScroll: true });
  }, [blocked, showingTable]);

  const schedule = (to: "table" | "reviews") => {
    pending.current = { to, origin: document.activeElement };
  };

  return { backToReviewsRef, moreOptionsRef, reviewsRootRef, tableRootRef, schedule };
}
