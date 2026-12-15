import { useLayoutEffect, useRef, useState } from "react";
import type { CodeSession } from "../session/codeSession";

export type FocusRequest = { path: string; claim(): boolean };
export type OpenFile = (path: string, source: HTMLElement, pin?: boolean) => void;

/** A one-shot request belongs to this Workbench mount, never to a restored checkout. */
export function useExplorerOpen(session: CodeSession) {
  const pending = useRef<AbortController | null>(null);
  const [request, setRequest] = useState<FocusRequest>();
  useLayoutEffect(() => () => pending.current?.abort(), [session]);

  const openFile: OpenFile = (path, source, pin) => {
    pending.current?.abort();
    const owner = new AbortController();
    pending.current = owner;
    const initial = document.activeElement;
    const cancel = () => owner.abort();
    // A different interaction wins, even when it later returns focus to the row.
    for (const type of ["pointerdown", "keydown", "focusin", "input"]) {
      document.addEventListener(type, cancel, { capture: true, signal: owner.signal });
    }
    window.addEventListener("blur", cancel, { signal: owner.signal });
    const active = () => {
      const state = session.store.getState();
      return !owner.signal.aborted && state.active === path && !state.loading && !state.diff && !state.error;
    };
    void session.open(path, pin).then(() => {
      const doc = session.find(path);
      if (!active() || !doc || doc.file.binary || doc.file.truncated) { cancel(); return; }
      setRequest({ path, claim() {
        const current = document.activeElement;
        const allowed = active() && !document.querySelector("dialog[open], [role=dialog]") &&
          (current === source || current === initial || (current === document.body && !source.isConnected));
        cancel();
        return allowed;
      } });
    }, cancel);
  };
  return { request, openFile };
}
