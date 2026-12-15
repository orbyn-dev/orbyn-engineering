import { useLayoutEffect, useRef } from "react";
import type { OpenCodeLocation } from "./ideModeStore";

/** A link may finish after the shell focuses main, or before its lazy route reports ready.
 * Clearing the consumed location must not cancel the file read's focus handoff. */
export function useLinkFocus(request: OpenCodeLocation | null) {
  const pending = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => pending.current?.abort(), []);
  useLayoutEffect(() => {
    if (!request) return;
    pending.current?.abort();
    const owner = new AbortController();
    pending.current = owner;
    const cancel = () => owner.abort();
    const options = { capture: true, signal: owner.signal };
    for (const type of ["pointerdown", "keydown", "input"]) {
      window.addEventListener(type, cancel, options);
    }
    document.addEventListener("focusin", event => {
      if (event.target !== document.getElementById("main")) cancel();
    }, options);
    window.addEventListener("blur", cancel, { signal: owner.signal });
  }, [request]);

  return pending;
}

export function linkJump(request: OpenCodeLocation, owner: AbortController | null) {
  return {
    line: request.line ?? 1, column: request.column ?? 1,
    revealEditor: () => !!owner && !owner.signal.aborted && window.innerWidth < 900,
    claimFocus() {
      if (!owner || owner.signal.aborted) return false;
      owner.abort();
      const active = document.activeElement;
      return active === document.body || active === document.getElementById("main");
    },
  };
}
