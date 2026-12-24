import { useLayoutEffect, useRef, useState } from "react";
import type { CodeSession } from "../session/codeSession";

export type FocusRequest = { path: string; claim(): boolean };
export type OpenFile = (path: string, source: HTMLElement, pin?: boolean) => void;

/** A one-shot request belongs to this Workbench mount, never to a restored checkout. */
export function useExplorerOpen(session: CodeSession) {
  const pending = useRef<AbortController | null>(null);
  const [request, setRequest] = useState<FocusRequest>();
  useLayoutEffect(() => () => pending.current?.abort(), [session]);

  const openAndFocus = (
    path: string,
    source: HTMLElement | null,
    pin?: boolean,
    jump?: { line: number; column: number },
  ) => {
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
    const nextJump = jump ? { ...jump, claimFocus: () => { const ok = active(); cancel(); return ok; } } : undefined;
    void session.open(path, pin, nextJump).then(() => {
      const doc = session.find(path);
      if (!active() || !doc || doc.file.binary || doc.file.truncated) { cancel(); return; }
      if (jump) return;
      setRequest({
        path,
        claim() {
          const current = document.activeElement;
          const allowed = active() && !document.querySelector("dialog[open], [role=dialog]") &&
            (source === null
              || current === source
              || current === initial
              || (current === document.body && !source.isConnected));
          cancel();
          return allowed;
        },
      });
    }, cancel);
  };

  const openFile: OpenFile = (path, source, pin) => openAndFocus(path, source, pin);
  const openFromPicker = (path: string, jump?: { line: number; column: number }) => {
    pending.current?.abort();
    const owner = new AbortController();
    pending.current = owner;
    const cancel = () => owner.abort();
    // Arm user-cancellation listeners after <Dialog>'s unmount microtask restores focus to the opener.
    const armTimer = setTimeout(() => {
      if (owner.signal.aborted) return;
      for (const type of ["pointerdown", "keydown", "input"]) {
        document.addEventListener(type, cancel, { capture: true, signal: owner.signal });
      }
      window.addEventListener("blur", cancel, { signal: owner.signal });
    }, 0);
    owner.signal.addEventListener("abort", () => clearTimeout(armTimer), { once: true });
    const active = () => {
      const state = session.store.getState();
      return !owner.signal.aborted && state.active === path && !state.loading && !state.diff && !state.error;
    };
    const nextJump = jump ? { ...jump, claimFocus: () => { const ok = active(); cancel(); return ok; } } : undefined;
    void session.open(path, true, nextJump).then(() => {
      const doc = session.find(path);
      if (!active() || !doc || doc.file.binary || doc.file.truncated) { cancel(); return; }
      if (jump) return;
      setRequest({
        path,
        claim() {
          const allowed = active() && !document.querySelector("dialog[open], [role=dialog]");
          cancel();
          return allowed;
        },
      });
    }, cancel);
  };

  return { request, openFile, openFromPicker };
}
