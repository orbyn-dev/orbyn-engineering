import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { tabbables } from "../../../ui/focusReturn";

export type RelatedFocusPhase = "idle" | "loading" | "not_offered" | "error" | "ready";

interface PendingIntent {
  kind: "check" | "retry" | "dismiss";
  candKey?: string;
  rowIndex?: number;
  owned: boolean;
  moved: boolean;
  osBlurred: boolean;
  activeEl: HTMLElement | null;
  rowEl?: HTMLElement | null;
}

const isLostFocus = (active: Element | null, dialog: Element | null) =>
  !active || !active.isConnected || active === document.body || active === document.documentElement || active === dialog;

function usable(el: HTMLElement | null | undefined): el is HTMLElement {
  if (!el || !el.isConnected || el.matches(":disabled") || el.closest("[inert], [hidden]")) return false;
  const s = getComputedStyle(el);
  return s.display !== "none" && s.visibility !== "hidden";
}

function resolveHostFallback(section: HTMLElement | null): HTMLElement | null {
  if (!section) return null;
  const dialog = section.closest("dialog");
  const scope = dialog ?? section.closest(".iss-detail") ?? section.parentElement;
  if (scope) {
    const outside = tabbables(scope).filter((el) => !section.contains(el));
    const after = outside.find((el) => (section.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0);
    if (after) return after;
    const before = [...outside].reverse().find((el) => (section.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_PRECEDING) !== 0);
    if (before) return before;
    const dialogFocus = dialog?.querySelector<HTMLElement>("[data-dialog-focus]");
    if (dialogFocus && usable(dialogFocus) && !section.contains(dialogFocus)) return dialogFocus;
  }
  const pageTitle = document.querySelector<HTMLElement>("[data-page-title]");
  return pageTitle && usable(pageTitle) && !section.contains(pageTitle) ? pageTitle : null;
}

const bindMap = <T extends HTMLElement>(ref: RefObject<Map<string, T>>, key: string) => (node: T | null) => { if (node) ref.current.set(key, node); else ref.current.delete(key); };

/** Preserves keyboard focus across async check/retry/refresh/dismiss transitions while respecting user moves and OS blur. */
export function useRelatedFocus({ phase, dismissBusy, shownKeys, allKeys }: {
  phase: RelatedFocusPhase;
  dismissBusy: boolean;
  shownKeys: string[];
  allKeys: string[];
}) {
  const sectionRef = useRef<HTMLElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const rowRefs = useRef(new Map<string, HTMLLIElement>());
  const dismissRefs = useRef(new Map<string, HTMLButtonElement>());
  const intentRef = useRef<PendingIntent | null>(null);
  const hostFallbackRef = useRef<HTMLElement | null>(null);
  const programmaticRef = useRef(false);
  const cleanupRef = useRef<(() => void) | null>(null);
  const blurSeqRef = useRef(0);

  const focusEl = useCallback((el: HTMLElement | null | undefined) => {
    if (!el || !el.isConnected) return;
    programmaticRef.current = true;
    try { el.focus(); } finally { programmaticRef.current = false; }
  }, []);

  const stopTracking = useCallback(() => {
    blurSeqRef.current += 1;
    cleanupRef.current?.();
    cleanupRef.current = null;
    intentRef.current = null;
  }, []);

  const startTracking = useCallback((intent: PendingIntent) => {
    stopTracking();
    intentRef.current = intent;
    hostFallbackRef.current = resolveHostFallback(sectionRef.current);
    if (!intent.owned) return;

    const insideOwned = (node: EventTarget | null) => {
      if (!(node instanceof Node) || !intentRef.current) return false;
      const c = intentRef.current;
      return c.kind === "dismiss" ? Boolean(c.rowEl?.contains(node)) : c.activeEl === node || Boolean(c.activeEl?.contains(node));
    };
    const markMoved = () => { if (intentRef.current) { blurSeqRef.current += 1; intentRef.current.moved = true; } };
    const onFocusOut = (e: FocusEvent) => {
      const c = intentRef.current;
      if (programmaticRef.current || !c?.owned || c.moved || !insideOwned(e.target)) return;
      if (e.relatedTarget !== null) { if (!insideOwned(e.relatedTarget)) markMoved(); return; }
      const seq = ++blurSeqRef.current;
      const target = e.target;
      queueMicrotask(() => {
        if (blurSeqRef.current !== seq || intentRef.current !== c || c.osBlurred) return;
        if (target instanceof Element && target.isConnected && !target.matches(":disabled") && !insideOwned(document.activeElement)) c.moved = true;
      });
    };
    const listeners: Array<[EventTarget, string, EventListener, boolean]> = [
      [window, "blur", () => { if (intentRef.current) intentRef.current.osBlurred = true; }, false],
      [window, "focus", () => { if (intentRef.current) intentRef.current.osBlurred = false; }, false],
      [document, "focusin", (e) => { if (!programmaticRef.current && intentRef.current?.owned) { intentRef.current.osBlurred = false; if (!insideOwned(e.target)) markMoved(); } }, true],
      [document, "pointerdown", (e) => {
        const pe = e as PointerEvent;
        if (pe.isPrimary !== false && (pe.pointerType === "touch" || pe.button === 0) && intentRef.current?.owned && !insideOwned(e.target)) markMoved();
      }, true],
      [document, "focusout", onFocusOut as EventListener, true],
    ];
    for (const [t, ev, fn, cap] of listeners) t.addEventListener(ev, fn, cap);
    cleanupRef.current = () => { for (const [t, ev, fn, cap] of listeners) t.removeEventListener(ev, fn, cap); };
  }, [stopTracking]);

  const beginCheck = useCallback((kind: "check" | "retry") => {
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const expected = kind === "retry" ? retryRef.current : triggerRef.current;
    startTracking({ kind, owned: Boolean(active && expected && (active === expected || expected.contains(active))), moved: false, osBlurred: false, activeEl: expected });
  }, [startTracking]);

  const beginDismiss = useCallback((candKey: string, rowIndex: number) => {
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const rowEl = rowRefs.current.get(candKey) ?? null;
    const btnEl = dismissRefs.current.get(candKey) ?? null;
    startTracking({ kind: "dismiss", candKey, rowIndex, owned: Boolean(active && (active === btnEl || rowEl?.contains(active))), moved: false, osBlurred: false, activeEl: btnEl, rowEl });
  }, [startTracking]);

  const prepareNotOffered = useCallback(() => { const f = resolveHostFallback(sectionRef.current); if (f) hostFallbackRef.current = f; }, []);
  const cancel = useCallback(() => { hostFallbackRef.current = null; stopTracking(); }, [stopTracking]);
  useEffect(() => cancel, [cancel]);

  const shownSig = JSON.stringify(shownKeys), allSig = JSON.stringify(allKeys);
  useLayoutEffect(() => {
    const intent = intentRef.current;
    if (!intent) return;
    const canRestore = intent.owned && !intent.moved && !intent.osBlurred;
    if (phase === "loading") {
      if (intent.kind === "retry" && canRestore && triggerRef.current?.isConnected) { intent.activeEl = triggerRef.current; focusEl(triggerRef.current); }
      return;
    }
    if (phase === "not_offered") {
      const fallback = hostFallbackRef.current;
      hostFallbackRef.current = null;
      if (canRestore && isLostFocus(document.activeElement, fallback?.closest("dialog") ?? null) && usable(fallback)) focusEl(fallback);
      return stopTracking();
    }
    if (dismissBusy) return;
    const dialog = sectionRef.current?.closest("dialog") ?? null;
    if (phase === "error") {
      if (canRestore && ((intent.kind === "retry" && (document.activeElement === triggerRef.current || isLostFocus(document.activeElement, dialog))) || (intent.kind === "dismiss" && isLostFocus(document.activeElement, dialog)))) {
        focusEl(retryRef.current ?? triggerRef.current);
      }
      stopTracking();
    } else if (phase === "ready") {
      if (intent.kind === "dismiss" && canRestore && !(JSON.parse(allSig) as string[]).includes(intent.candKey!) && isLostFocus(document.activeElement, dialog)) {
        const shown = JSON.parse(shownSig) as string[];
        const nextKey = shown.length > 0 ? shown[Math.min(intent.rowIndex!, shown.length - 1)] : undefined;
        focusEl((nextKey ? dismissRefs.current.get(nextKey) : null) ?? triggerRef.current);
      } else if (intent.kind === "retry" && canRestore && isLostFocus(document.activeElement, dialog)) focusEl(triggerRef.current);
      stopTracking();
    }
  }, [phase, dismissBusy, shownSig, allSig, focusEl, stopTracking]);

  return { sectionRef, triggerRef, retryRef, bindRow: useCallback((k: string) => bindMap(rowRefs, k), []), bindDismiss: useCallback((k: string) => bindMap(dismissRefs, k), []), beginCheck, beginDismiss, prepareNotOffered, cancel };
}
