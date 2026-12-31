import { useEffect, useId, useLayoutEffect, useRef, type FocusEvent as ReactFocusEvent, type PointerEvent } from "react";
import { create } from "zustand";
import type { MenuItem } from "../../ui/Menu";

/** The window's File, Edit, View and Window commands, offered to a page whose own menu can hold them. */
export interface AppMenuHost {
  /** Remembers the field and selection the Edit items act on; the result builds the items for it. */
  capture(from: EventTarget | null): () => MenuItem[];
}

interface AppMenuState {
  /** Set while the window draws its own frame (Windows); null where the system has a menu bar. */
  host: AppMenuHost | null;
  /** Mounted page menus that hold the app menu. */
  holders: number;
}

export const useAppMenu = create<AppMenuState>(() => ({ host: null, holders: 0 }));

/** While mounted, this page's menu holds the app menu, so the window bar does not repeat its button. */
export function useHoldAppMenu() {
  useLayoutEffect(() => {
    useAppMenu.setState((state) => ({ holders: state.holders + 1 }));
    return () => useAppMenu.setState((state) => ({ holders: state.holders - 1 }));
  }, []);
}

/** Snapshots what had focus before a menu button takes it, whether by pointer or Tab. */
export function useFocusCapture<T>(snapshot: (from: EventTarget | null) => T | null) {
  const previous = useRef<T | null>(null);
  const captured = useRef(false);
  const id = useId();
  const latest = useRef(snapshot);
  useLayoutEffect(() => { latest.current = snapshot; });
  // Keyboard focus also clears contenteditable selections before onFocus.
  useEffect(() => {
    const capture = (event: FocusEvent) => {
      const to = event.relatedTarget;
      if (captured.current || !(to instanceof HTMLElement) || to.dataset.focusCapture !== id) return;
      previous.current = latest.current(event.target);
      captured.current = true;
    };
    document.addEventListener("blur", capture, true);
    return () => document.removeEventListener("blur", capture, true);
  }, [id]);
  const release = () => { captured.current = false; };
  return {
    /** The snapshot for a menu opening from `trigger`, taken once. */
    take(trigger: HTMLElement | null): T | null {
      release();
      const taken = previous.current ?? (document.activeElement !== trigger ? snapshot(document.activeElement) : null);
      previous.current = null;
      return taken;
    },
    handlers: (open: boolean) => ({
      "data-focus-capture": id,
      // Capture before pointer focus can collapse a contenteditable selection.
      onPointerDown(event: PointerEvent<HTMLButtonElement>) {
        if (open || !event.isPrimary || event.button !== 0) return;
        if (document.activeElement !== event.currentTarget) previous.current = snapshot(document.activeElement);
        captured.current = true;
      },
      onPointerUp: release,
      onPointerCancel: release,
      onBlur: release,
      // Focus moves to the button before click.
      onFocus(event: ReactFocusEvent<HTMLButtonElement>) {
        if (captured.current) return release();
        if (event.relatedTarget !== event.currentTarget) previous.current = snapshot(event.relatedTarget);
      },
    }),
  };
}
