import { useEffect, useRef } from "react";

type Origin = { page: string; href: string; disclosure: boolean };

/** Work replaces its opener's rail. Restore the equivalent control on the new rail. */
export function useRailFocus(page: string, ready: boolean, settings: boolean) {
  const work = useRef<Origin | null>(null);
  const preferences = useRef<Origin | null>(null);
  useEffect(() => {
    if (settings) return;
    const capture = (event: MouseEvent) => {
      if (event.button || event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
      const anchor = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>(".sidebar a[href]") : null;
      const href = anchor?.getAttribute("href");
      if (!anchor || !href || href === page) return;
      const disclosure = !!anchor.closest(".sidebar-ws-disclosure");
      const origin = { page, href, disclosure };
      if (href.startsWith("#/settings")) preferences.current = origin;
      // Inbox keeps the chat rail mounted. Let route focus restore the draft when the user returns.
      else if (href === "#/crew/inbox" || href.startsWith("#/crew/inbox?")) work.current = null;
      else if (anchor.closest(".sidebar-nav") && !anchor.closest(".workspace-tools")) work.current = origin;
    };
    document.addEventListener("click", capture, true);
    return () => document.removeEventListener("click", capture, true);
  }, [settings, page]);

  useEffect(() => {
    if (!ready || settings) return;
    const origin = preferences.current ?? work.current;
    preferences.current = null;
    if (!origin || origin.page !== page) return;
    if (origin === work.current) work.current = null;
    const rail = document.querySelector<HTMLElement>(".sidebar:not([inert])");
    const target = origin.disclosure
      ? rail?.querySelector<HTMLElement>(".sidebar-ws-disclosure button")
      : Array.from(rail?.querySelectorAll("a") ?? []).find(link => link.getAttribute("href") === origin.href);
    (target ?? document.querySelector<HTMLElement>("[data-sidebar-toggle]"))?.focus({ preventScroll: true });
  }, [page, ready, settings]);
}
