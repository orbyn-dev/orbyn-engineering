import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { viewportBounds } from "../../../ui/usePopover";

const DEFAULT_STRIP_FADE = 24;
const OVERSIZED_HEADER_CLEARANCE = 44;
const DIALOG_OR_POPUP_SELECTOR = 'dialog[open], [role="dialog"], [role="menu"], [role="listbox"]';

function readStripFade(strip: HTMLElement, fadeClearance?: number): number {
  if (fadeClearance !== undefined && Number.isFinite(fadeClearance)) return Math.max(0, fadeClearance);
  const raw = getComputedStyle(strip).getPropertyValue("--settings-strip-fade").trim();
  const parsed = raw ? Number.parseFloat(raw) : Number.NaN;
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : DEFAULT_STRIP_FADE;
}

/** Scrolls `.settings-scroll` so the focused control remains visible after relayout or zoom changes. */
export function revealFocusedInScroller(scroller: HTMLElement, active: HTMLElement, pad = 16): boolean {
  if (scroller.clientHeight <= 0 || !scroller.contains(active) || active === scroller || active.closest(DIALOG_OR_POPUP_SELECTOR) !== null) {
    return false;
  }

  const scrollerRect = scroller.getBoundingClientRect();
  const activeRect = active.getBoundingClientRect();
  if (scrollerRect.height <= 0 || activeRect.height <= 0) return false;

  const scale = viewportBounds().scale;
  const topDelta = (activeRect.top - scrollerRect.top) / scale;
  const bottomDelta = (activeRect.bottom - scrollerRect.bottom) / scale;
  const activeH = activeRect.height / scale;
  const effPad = Math.min(pad, Math.max(0, Math.floor((scroller.clientHeight - activeH) / 2)));
  const maxScroll = Math.max(0, scroller.scrollHeight - scroller.clientHeight);

  let next: number;
  if (activeH >= scroller.clientHeight) {
    if (topDelta >= 0 && topDelta <= scroller.clientHeight - OVERSIZED_HEADER_CLEARANCE) return false;
    next = scroller.scrollTop + (topDelta - effPad);
  } else if (topDelta < effPad) next = scroller.scrollTop + (topDelta - effPad);
  else if (bottomDelta > -effPad) next = scroller.scrollTop + (bottomDelta + effPad);
  else return false;

  const clamped = Math.max(0, Math.min(maxScroll, next));
  if (Math.abs(clamped - scroller.scrollTop) < 0.5) return false;
  scroller.scrollTop = clamped;
  return true;
}

/** Scrolls `.settings-nav-strip` so an active or focused link clears the bilateral edge fade. */
export function revealStripItem(strip: HTMLElement, item: HTMLElement, fadeClearance?: number): boolean {
  if (item === strip || !strip.contains(item)) return false;
  if (strip.clientWidth <= 0) {
    item.scrollIntoView?.({ inline: "nearest", block: "nearest" });
    return false;
  }

  const stripRect = strip.getBoundingClientRect();
  const itemRect = item.getBoundingClientRect();
  const useOffset = item.offsetParent === strip || stripRect.width <= 0 || itemRect.width <= 0;
  const scale = useOffset ? 1 : viewportBounds().scale;
  const left = useOffset ? item.offsetLeft : (itemRect.left - stripRect.left) / scale + strip.scrollLeft;
  const itemW = useOffset ? item.offsetWidth : itemRect.width / scale;
  if (itemW <= 0) return false;

  const right = left + itemW;
  const fade = readStripFade(strip, fadeClearance);
  const pad = Math.min(fade, Math.max(0, Math.floor((strip.clientWidth - itemW) / 2)));
  const maxScroll = Math.max(0, strip.scrollWidth - strip.clientWidth);
  const cur = strip.scrollLeft;

  let next: number;
  if (itemW >= strip.clientWidth) {
    if (left >= cur && left <= cur + strip.clientWidth - OVERSIZED_HEADER_CLEARANCE) return false;
    next = left;
  } else if (left - pad < cur) next = left - pad;
  else if (right + pad > cur + strip.clientWidth) next = right + pad - strip.clientWidth;
  else return false;

  const clamped = Math.max(0, Math.min(maxScroll, next));
  if (Math.abs(clamped - cur) < 0.5) return false;
  strip.scrollLeft = clamped;
  return true;
}

/** Keeps the currently focused control inside `.settings-scroll` revealed across relayouts unless user scrolled away. */
export function useSettingsFocusReveal(scrollRef: RefObject<HTMLElement | null>, narrow: boolean): void {
  const userScrolledAway = useRef(false);
  const mountedRef = useRef(false);

  const reveal = useCallback(() => {
    if (userScrolledAway.current) return;
    const scroller = scrollRef.current;
    if (!scroller) return;
    const active = document.activeElement;
    if (active instanceof HTMLElement) revealFocusedInScroller(scroller, active);
  }, [scrollRef]);

  useLayoutEffect(() => {
    if (!mountedRef.current) { mountedRef.current = true; return; }
    reveal();
    const frame = typeof requestAnimationFrame === "function" ? requestAnimationFrame(reveal) : 0;
    return () => { if (frame) cancelAnimationFrame(frame); };
  }, [narrow, reveal]);

  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    const markUserScrolled = () => { userScrolledAway.current = true; };
    const onPointerDown = (event: Event) => { if (event.target === scroller) userScrolledAway.current = true; };
    const clearUserScrolled = () => { userScrolledAway.current = false; };
    const listeners: [string, EventListener, AddEventListenerOptions?][] = [
      ["wheel", markUserScrolled, { passive: true }],
      ["touchmove", markUserScrolled, { passive: true }],
      ["pointerdown", onPointerDown, { passive: true }],
      ["focusin", clearUserScrolled],
      ["keydown", clearUserScrolled],
    ];
    for (const [ev, fn, opts] of listeners) scroller.addEventListener(ev, fn, opts);
    window.addEventListener("resize", reveal);

    let observer: ResizeObserver | undefined;
    if (typeof ResizeObserver !== "undefined") {
      observer = new ResizeObserver(reveal);
      observer.observe(scroller);
      const body = scroller.querySelector(".settings-body");
      if (body) observer.observe(body);
    }
    return () => {
      for (const [ev, fn] of listeners) scroller.removeEventListener(ev, fn);
      window.removeEventListener("resize", reveal);
      observer?.disconnect();
    };
  }, [scrollRef, reveal]);
}
