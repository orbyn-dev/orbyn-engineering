import { ChevronDown, Minus, Square, X, Copy } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { MouseEvent } from "react";
import { parseWindowChrome, readWindowChrome, windowChromeAction } from "../api/windowChrome";
import type { ChromeRequest, WindowChromeState } from "../api/windowChrome";
import { useUi } from "../product/state/ui";
import "../styles/window-chrome.css";

const INTERACTIVE = "a,button,input,select,textarea,summary,label,[role=button],[role=tab],[role=menu],[role=menuitem],[contenteditable=true],[tabindex]";
const interactive = (event: MouseEvent<HTMLElement>) => event.target instanceof Element && !!event.target.closest(INTERACTIVE);

export function useWindowChrome() {
  const [state, setState] = useState<WindowChromeState | null>(null);
  const live = useRef(false);
  const revision = useRef(0);
  const sequence = useRef(0);
  const prepared = useRef(false);
  const generation = useRef<string | null>(null);
  const staleRetries = useRef(0);
  const run = useCallback(async (request: ChromeRequest) => {
    const observed = revision.current;
    const requestId = ++sequence.current;
    const answer = await windowChromeAction(request);
    if (live.current && observed === revision.current && requestId === sequence.current) { generation.current = answer.supported ? answer.generation : null; setState(answer.supported ? answer : null); }
    return answer;
  }, []);
  const action = useCallback((request: ChromeRequest) => {
    void run(request).catch(() => useUi.getState().pushToast("Couldn’t update the window. Try again."));
  }, [run]);
  useEffect(() => {
    live.current = true;
    const receive = (event: Event) => {
      try {
        const next = parseWindowChrome((event as CustomEvent<unknown>).detail);
        revision.current += 1;
        generation.current = next.supported ? next.generation : null;
        setState(next.supported ? next : null);
      } catch { /* Ignore malformed unsolicited state, preserving the last native observation. */ }
    };
    const refresh = () => { void run({ action: "status" }).catch(() => undefined); };
    window.addEventListener("orbyn-window-chrome", receive);
    window.addEventListener("focus", refresh);
    const observed = revision.current;
    const requestId = ++sequence.current;
    void readWindowChrome().then(next => { if (live.current && observed === revision.current && requestId === sequence.current) { generation.current = next?.generation ?? null; setState(next); } }, () => undefined);
    return () => {
      live.current = false;
      prepared.current = false;
      const owned = generation.current;
      generation.current = null;
      // A disappearing toolbar cannot leave its document frameless. A replacement document rejects this old lease.
      if (owned !== null) void windowChromeAction({ action: "release", generation: owned }).catch(() => undefined);
      window.removeEventListener("orbyn-window-chrome", receive);
      window.removeEventListener("focus", refresh);
    };
  }, [run]);
  useEffect(() => {
    if (!state?.supported || state.enabled || prepared.current) return;
    // This effect runs after the integrated toolbar has committed. Failure leaves the native frame available.
    prepared.current = true;
    void run({ action: "ready", generation: state.generation }).catch(error => {
      if (!live.current) return;
      if ((error === "stale_document" || error instanceof Error && error.message === "stale_document") && staleRetries.current++ < 2) {
        prepared.current = false;
        void run({ action: "status" }).catch(() => setState(null));
      } else setState(null);
    });
  }, [state, run]);
  const onMouseDown = (event: MouseEvent<HTMLElement>) => {
    if (event.button !== 0 || !state?.enabled) return;
    if (interactive(event)) { action({ action: "reset_drag" }); return; }
    event.preventDefault();
    action({ action: "drag" });
  };
  const onContextMenu = (event: MouseEvent<HTMLElement>) => {
    if (interactive(event) || !state?.enabled) return;
    event.preventDefault(); action({ action: "system_menu" });
  };
  return state?.supported ? { state, run, action, dragProps: { onMouseDown, onContextMenu } } : null;
}

export function WindowChrome({ chrome }: { chrome: NonNullable<ReturnType<typeof useWindowChrome>> }) {
  const menu = useRef<HTMLButtonElement>(null);
  const busy = useRef(false);
  const [expanded, setExpanded] = useState(false);
  const { run, action, state } = chrome;
  const openMenu = useCallback(async () => {
    const button = menu.current;
    if (!button || button.disabled || busy.current) return;
    const anchor = button.getBoundingClientRect();
    const route = location.hash;
    busy.current = true; setExpanded(true);
    try { await run({ action: "app_menu", x: anchor.left, y: anchor.bottom }); }
    catch { useUi.getState().pushToast("Couldn’t open the app menu. Try again."); }
    finally {
      busy.current = false;
      if (menu.current) {
        setExpanded(false);
        // A chosen command can move focus to a destination. Cancellation restores the originating control.
        if (location.hash === route && (!document.activeElement || document.activeElement === document.body || document.activeElement === button)) button.focus();
      }
    }
  }, [run]);
  useEffect(() => {
    let alt = false;
    const down = (event: KeyboardEvent) => {
      if (event.key === "Alt" && !event.ctrlKey && !event.metaKey && !event.shiftKey) { alt = true; return; }
      alt = false;
      if (event.key === "F10" && !event.ctrlKey && !event.shiftKey && !event.metaKey && !event.altKey) { event.preventDefault(); void openMenu(); }
      if (event.key === " " && event.altKey && !event.ctrlKey && !event.metaKey) { event.preventDefault(); action({ action: "system_menu" }); }
    };
    const up = (event: KeyboardEvent) => { if (event.key === "Alt" && alt) { event.preventDefault(); alt = false; void openMenu(); } };
    const blur = () => { alt = false; };
    document.addEventListener("keydown", down); document.addEventListener("keyup", up); window.addEventListener("blur", blur);
    return () => { document.removeEventListener("keydown", down); document.removeEventListener("keyup", up); window.removeEventListener("blur", blur); };
  }, [openMenu, action]);
  return <>
    <button type="button" ref={menu} className="window-menu" disabled={!state.enabled} aria-label="App menu" aria-haspopup="menu" aria-expanded={expanded} onClick={() => void openMenu()}>Menu <ChevronDown size={11} aria-hidden /></button>
    <span className="window-captions">
      <button type="button" disabled={!state.enabled} aria-label="Minimize window" title="Minimize" onClick={() => action({ action: "minimize" })}><Minus size={12} aria-hidden /></button>
      <button type="button" disabled={!state.enabled} aria-label={state.maximized || state.fullscreen ? "Restore window" : "Maximize window"} title={state.maximized || state.fullscreen ? "Restore" : "Maximize"} onClick={() => action({ action: "toggle_maximize" })}>{state.maximized || state.fullscreen ? <Copy size={11} aria-hidden /> : <Square size={10} aria-hidden />}</button>
      <button type="button" className="window-close" disabled={!state.enabled} aria-label="Close window" title="Close" onClick={() => action({ action: "close" })}><X size={13} aria-hidden /></button>
    </span>
  </>;
}
