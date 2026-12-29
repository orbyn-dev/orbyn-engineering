import { create } from "zustand";
import { useUi } from "../../../product/state/ui";
import { parseRoute } from "../../../product/state/route";
import type { BotSessionFocusStore } from "./types";

/** Tracks the currently focused bot session from sidebar/thread navigation. */
export const useBotSessionFocus = create<BotSessionFocusStore>((set, get) => ({
  focused: null,
  focus: (session) => {
    if (get().focused?.recovery) useUi.getState().retireRecoveryTab();
    set({ focused: session });
  },
  clear: () => {
    if (get().focused?.recovery) useUi.getState().retireRecoveryTab();
    set({ focused: null });
  },
}));

if (typeof window !== "undefined") {
  window.addEventListener("hashchange", () => {
    const { focused, clear } = useBotSessionFocus.getState();
    if (!focused) return;
    const route = parseRoute(window.location.hash);
    if (focused.threadId && route.name === "thread" && route.id === focused.threadId) return;
    clear();
  });
}
