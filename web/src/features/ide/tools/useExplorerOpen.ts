import { useLayoutEffect, useRef, useState } from "react";
import type { CodeSession } from "../session/codeSession";

export type FocusRequest = { path: string; claim(): boolean };
export type OpenFile = (path: string, source: HTMLElement, pin?: boolean) => void;

/** A one-shot request belongs to this Workbench mount, never to a restored checkout. */
export function useExplorerOpen(session: CodeSession) {
  const pending = useRef<AbortController | null>(null);
  const [request, setRequest] = useState<FocusRequest>();
  useLayoutEffect(() => () => pending.current?.abort(), [session]);

  const openTracked = (
    path: string,
    pin: boolean | undefined,
    armCancel: (owner: AbortController, cancel: () => void) => void,
    canClaimFocus: () => boolean,
    jump?: { line: number; column: number },
  ) => {
    pending.current?.abort();
    const owner = new AbortController();
    pending.current = owner;
    const cancel = () => owner.abort();
    armCancel(owner, cancel);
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
          const allowed = active() && !document.querySelector("dialog[open], [role=dialog]") && canClaimFocus();
          cancel();
          return allowed;
        },
      });
    }, cancel);
  };

  const openFile: OpenFile = (path, source, pin) => {
    const initial = document.activeElement;
    openTracked(
      path,
      pin,
      (owner, cancel) => {
        // A different interaction wins, even when it later returns focus to the row.
        for (const type of ["pointerdown", "keydown", "focusin", "input"]) {
          document.addEventListener(type, cancel, { capture: true, signal: owner.signal });
        }
        window.addEventListener("blur", cancel, { signal: owner.signal });
      },
      () => {
        const current = document.activeElement;
        return current === source || current === initial || (current === document.body && !source.isConnected);
      },
    );
  };

  const openFromPicker = (path: string, jump?: { line: number; column: number }) => {
    openTracked(
      path,
      true,
      (owner, cancel) => {
        // Arm user-cancellation listeners after <Dialog>'s unmount microtask restores focus to the opener.
        const armTimer = setTimeout(() => {
          if (owner.signal.aborted) return;
          for (const type of ["pointerdown", "keydown", "input"]) {
            document.addEventListener(type, cancel, { capture: true, signal: owner.signal });
          }
          window.addEventListener("blur", cancel, { signal: owner.signal });
        }, 0);
        owner.signal.addEventListener("abort", () => clearTimeout(armTimer), { once: true });
      },
      () => true,
      jump,
    );
  };

  return { request, openFile, openFromPicker };
}
